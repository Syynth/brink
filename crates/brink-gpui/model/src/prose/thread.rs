//! The prose checker's own thread (decision log 2026-12-04, "The GPUI
//! studio checks prose on its own thread").
//!
//! A spell check on macOS is a blocking call into the system's spell
//! server, which can stall for seconds. On the analysis worker that held up
//! every query queued behind it, a ⌘-click's definition among them (#3730).
//! Here it holds up only other prose checks.
//!
//! The worker takes what a check reads from its session ([`ProseText`]) and
//! hands it over with the query's reply channel, so this thread needs no
//! session and answers the asker directly. Jobs are handled in the order
//! they were sent, so a check sees the text of the edits queued before it.

use super::{Checker, Grammar, ModelChunk, ModelReport, ProseText};
use crate::query::QueryResult;
use crate::worker::Response;

/// What the worker asks of the prose thread.
pub(crate) enum Job {
    /// A new project, so a new checker: a project's spell document and its
    /// caches are its own.
    Reset,
    /// Check one file's prose and answer `reply` with
    /// [`QueryResult::Prose`].
    Check {
        text: ProseText,
        dictionary: Vec<String>,
        dialect: Option<String>,
        grammar: Grammar,
        reply: async_channel::Sender<QueryResult>,
    },
    /// Start a grammar-model check of `texts`, prose spans of `path`. How
    /// it ends goes out as [`Response::GrammarChecked`].
    CheckGrammar {
        path: String,
        texts: Vec<String>,
        dictionary: Vec<String>,
        dialect: Option<String>,
    },
    /// One chunk of a model check came back, from the thread that waited on
    /// it. Not sent by the worker.
    ChunkDone(ModelChunk),
}

/// A handle on the prose thread. Dropping it closes the job channel, which
/// ends the thread and drops the checker.
pub(crate) struct ProseThread {
    jobs: async_channel::Sender<Job>,
}

impl ProseThread {
    /// Start the thread. It tells `responses` how each grammar-model check
    /// ended.
    pub(crate) fn spawn(responses: async_channel::Sender<Response>) -> Self {
        let (jobs, rx) = async_channel::unbounded::<Job>();
        // Weak, as the worker's own is: the model's waiting threads must not
        // keep the channel open after this handle is gone.
        let to_self = jobs.downgrade();
        std::thread::Builder::new()
            .name("brink-prose".to_owned())
            .spawn(move || run(&rx, &responses, &to_self))
            .expect("spawning the prose thread");
        Self { jobs }
    }

    /// Queue a job. Never blocks; fails only once the thread is gone.
    pub(crate) fn send(&self, job: Job) {
        let _ = self.jobs.send_blocking(job);
    }
}

fn run(
    jobs: &async_channel::Receiver<Job>,
    responses: &async_channel::Sender<Response>,
    to_self: &async_channel::WeakSender<Job>,
) {
    let mut checker = Checker::default();
    // How a model check's waiting threads hand a chunk back: a job like any
    // other, so it is handled in order with the checks around it.
    let report: ModelReport = {
        let to_self = to_self.clone();
        std::sync::Arc::new(move |chunk| {
            if let Some(tx) = to_self.upgrade() {
                let _ = tx.send_blocking(Job::ChunkDone(chunk));
            }
        })
    };
    while let Ok(job) = jobs.recv_blocking() {
        match job {
            Job::Reset => checker = Checker::default(),
            Job::Check {
                text,
                dictionary,
                dialect,
                grammar,
                reply,
            } => {
                let lints = checker.check(&text, &dictionary, dialect.as_deref(), grammar);
                // A dropped receiver just means the asker moved on.
                let _ = reply.send_blocking(QueryResult::Prose(lints));
            }
            Job::CheckGrammar {
                path,
                texts,
                dictionary,
                dialect,
            } => {
                let outcome =
                    checker.check_grammar(&path, texts, &dictionary, dialect.as_deref(), &report);
                if let Some(outcome) = outcome
                    && responses
                        .send_blocking(Response::GrammarChecked { path, outcome })
                        .is_err()
                {
                    return;
                }
            }
            Job::ChunkDone(chunk) => {
                if let Some((path, outcome)) = checker.model_chunk_done(chunk, &report)
                    && responses
                        .send_blocking(Response::GrammarChecked { path, outcome })
                        .is_err()
                {
                    return;
                }
            }
        }
    }
}
