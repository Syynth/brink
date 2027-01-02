//! Checking the stories in the background, and telling the client what is wrong.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use tokio::sync::Notify;
use tower_lsp::Client;
use tower_lsp::lsp_types::notification::Notification;
use tower_lsp::lsp_types::{
    Diagnostic, DidChangeWatchedFilesRegistrationOptions, Registration, Unregistration, Url,
};

use crate::client::watcher;
use crate::stories::{Stories, lock};

/// Sent when everything that changed has been checked and the problems are
/// published, also when there are none. The tests wait for it (#695). Clients
/// that don't know a `$/` message ignore it.
pub(crate) enum BackgroundAnalysisComplete {}

impl Notification for BackgroundAnalysisComplete {
    type Params = BackgroundAnalysisCompleteParams;
    const METHOD: &'static str = "$/brink/backgroundAnalysisComplete";
}

#[derive(Debug, serde::Serialize, serde::Deserialize)]
pub(crate) struct BackgroundAnalysisCompleteParams {
    /// How many files there are in all the stories.
    file_count: usize,
}

/// Check the stories whenever `changed` says that something in them changed.
/// Nothing else publishes problems, so the client gets them in order.
pub async fn check_loop(stories: Arc<Mutex<Stories>>, changed: Arc<Notify>, client: Client) {
    let mut published: BTreeMap<PathBuf, Vec<Diagnostic>> = BTreeMap::new();
    let mut watched: BTreeSet<PathBuf> = BTreeSet::new();
    let mut watch_count = 0;
    loop {
        changed.notified().await;
        // Let other changes that have arrived already go first.
        tokio::task::yield_now().await;

        let (problems, file_count, to_watch) = {
            let mut stories = lock(&stories);
            let problems = stories.check();
            (
                problems,
                stories.file_count(),
                stories.other_files_to_watch(),
            )
        };
        for (path, problems) in problems {
            let old = published.get(&path).map_or(&[][..], Vec::as_slice);
            if old == problems {
                continue;
            }
            if let Ok(uri) = Url::from_file_path(&path) {
                client
                    .publish_diagnostics(uri, problems.clone(), None)
                    .await;
            }
            if problems.is_empty() {
                published.remove(&path);
            } else {
                published.insert(path, problems);
            }
        }
        if to_watch != watched {
            let relative = lock(&stories).takes_relative_patterns();
            watch_count += 1;
            watch(&client, &to_watch, relative, watch_count);
            watched = to_watch;
        }
        client
            .send_notification::<BackgroundAnalysisComplete>(BackgroundAnalysisCompleteParams {
                file_count,
            })
            .await;
    }
}

/// Ask the client to watch these files, and none of those it was asked to
/// before. It doesn't wait for an answer, because some clients never give one.
/// `count` is how many times it has asked.
fn watch(client: &Client, files: &BTreeSet<PathBuf>, relative: bool, count: u32) {
    const METHOD: &str = "workspace/didChangeWatchedFiles";
    // Each time has its own id, so answers that come late can't mix them up.
    let id = |count: u32| format!("brink-other-files-watcher-{count}");
    let watchers: Vec<_> = (files.iter())
        .filter_map(|path| watcher(path, relative))
        .collect();
    let options = DidChangeWatchedFilesRegistrationOptions { watchers };
    let registration = Registration {
        id: id(count),
        method: METHOD.to_owned(),
        register_options: serde_json::to_value(options).ok(),
    };
    let previous = (count > 1).then(|| Unregistration {
        id: id(count - 1),
        method: METHOD.to_owned(),
    });
    let client = client.clone();
    tokio::spawn(async move {
        if let Err(error) = client.register_capability(vec![registration]).await {
            tracing::warn!("failed to watch the project's other files: {error}");
        }
        if let Some(previous) = previous {
            let _ = client.unregister_capability(vec![previous]).await;
        }
    });
}
