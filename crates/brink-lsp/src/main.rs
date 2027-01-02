mod adapters;
mod backend;
mod checker;
mod client;
mod code_actions;
mod convert;
mod semantic_tokens;
mod stories;

use std::sync::{Arc, Mutex};

use tokio::sync::Notify;
use tower_lsp::{LspService, Server};

use crate::backend::Backend;
use crate::stories::Stories;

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
    Server::new(stdin, stdout, socket).serve(service).await;
}
