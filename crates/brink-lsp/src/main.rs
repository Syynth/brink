mod adapters;
mod backend;
mod checker;
mod client;
mod code_actions;
mod convert;
mod navigation;
mod semantic_tokens;
mod stories;
mod story;

use std::sync::{Arc, Mutex};

use tokio::sync::Notify;
use tower_lsp::{LspService, Server};

use crate::backend::Backend;
use crate::stories::Stories;

/// How many requests can be worked on at the same time. An edit counts as one, so
/// with only a few it would wait for the answers to others.
const MAX_REQUESTS: usize = 64;

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .init();

    let stdin = tokio::io::stdin();
    let stdout = tokio::io::stdout();

    let stories = Arc::new(Mutex::new(Stories::default()));
    let changed = Arc::new(Notify::new());
    let (service, socket) = LspService::new(|client| {
        tokio::spawn(checker::check_loop(
            Arc::clone(&stories),
            Arc::clone(&changed),
            client.clone(),
        ));
        Backend::new(client, stories, changed)
    });
    Server::new(stdin, stdout, socket)
        .concurrency_level(MAX_REQUESTS)
        .serve(service)
        .await;
}
