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

/// What there is to tell the client once every story has been checked.
struct Results {
    problems: BTreeMap<PathBuf, Vec<Diagnostic>>,
    file_count: usize,
    to_watch: BTreeSet<PathBuf>,
}

/// Check the stories that changed. `None` if something else changed meanwhile.
///
/// The stories are locked only between checks. An edit to the one that is being
/// checked ends its check.
fn check(stories: &Mutex<Stories>) -> Option<Results> {
    let unchecked = lock(stories).unchecked();
    for id in unchecked {
        let to_check = lock(stories).start_check(&id);
        if let Some(to_check) = to_check {
            let checked = to_check.run()?;
            lock(stories).take_checked(checked);
        }
    }
    let mut stories = lock(stories);
    Some(Results {
        problems: stories.new_problems()?,
        file_count: stories.file_count(),
        to_watch: stories.other_files_to_watch(),
    })
}

/// Check the stories whenever `changed` says that something in them changed, or
/// a moment later if the author is typing. Nothing else publishes problems, so
/// the client gets them in order.
pub async fn check_loop(stories: Arc<Mutex<Stories>>, changed: Arc<Notify>, client: Client) {
    let mut published: BTreeMap<PathBuf, Vec<Diagnostic>> = BTreeMap::new();
    let mut watched: BTreeSet<PathBuf> = BTreeSet::new();
    let mut watch_count = 0;
    loop {
        changed.notified().await;
        // Let other changes that have arrived already go first.
        tokio::task::yield_now().await;
        loop {
            let pause = lock(&stories).pause();
            let Some(pause) = pause else {
                break;
            };
            // Something that isn't typing ends the pause.
            tokio::select! {
                () = tokio::time::sleep(pause) => {}
                () = changed.notified() => {}
            }
        }

        let to_check = Arc::clone(&stories);
        let results = tokio::task::spawn_blocking(move || check(&to_check)).await;
        let results = results.unwrap_or_else(|error| {
            tracing::error!("a check failed: {error}");
            None
        });
        // What changed meanwhile has said so, which starts the next check.
        let Some(Results {
            problems,
            file_count,
            to_watch,
        }) = results
        else {
            continue;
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
