//! The analysis worker — `docs/gpui-studio-spec.md` §3.3.
//!
//! The single [`IdeSession`] lives here, on a thread of its own, and the UI
//! never touches it. That is possible because `IdeSession` is already
//! `Send` (`brink-lsp` runs one as `Arc<Mutex<NativeProjects>>` under a
//! multi-threaded server), so it **moves** rather than being shared: no
//! salsa snapshot handles, no `ProjectDb: Clone`, and above all no
//! `cancel_others` blocking a keystroke for an unbounded cooperative-
//! cancellation interval.
//!
//! Everything crossing back is **plain data** — offsets, strings, enums.
//! No db handle, no salsa reference, nothing borrowing the session.
//!
//! **Offsets, not line/column.** Positions cross the boundary as byte
//! ranges. Converting to line/column needs a `LineIndex` per file, which is
//! O(file); doing that for every file on every keystroke would put an
//! O(project) term back on the hot path for the sake of files nobody is
//! looking at. The UI resolves positions for the one document it paints,
//! where it already holds the text.
//!
//! **Coalescing is not debounce** (ruled 2026-09-04, "No debounce"). The
//! loop never waits before starting work. It does drain everything already
//! queued before analyzing, because an edit superseded by a later edit to
//! the same file has no result anyone will ever see — that is declining to
//! do dead work, not delaying live work.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::time::Instant;

use brink_db::Language;
use brink_ide::session::IdeSession;

use crate::cues::CueLine;
use crate::play::{PlayCommand, PlayOutcome, PlaySlot};
use crate::query::{QueryKind, QueryResult};
use brink_ir::hir::projection::range_key;
use brink_ir::{Severity, SymbolKind};

/// Byte-offset range key, as the classifiers want it.
pub type Kinds = BTreeMap<(u32, u32), SymbolKind>;

/// One diagnostic, positioned in bytes. See the module doc on why this is
/// not an `lsp_types::Diagnostic`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diagnostic {
    pub start: u32,
    pub end: u32,
    pub severity: Severity,
    pub code: String,
    pub message: String,
}

/// What the UI asks of the worker.
#[derive(Debug)]
pub enum Request {
    /// Discard any current project and load the one rooted at `root`.
    ///
    /// `entry` is a human's explicit choice of entry (root-relative): the
    /// story-file door of the 2026-08-23 ruling, "A project is anchored on
    /// a FILE". It beats the `brink.toml`'s `[project] entry`, on open and
    /// on every later edit to the config. `None` is the config's door: the
    /// config names the entry, or nothing does.
    Open {
        root: PathBuf,
        entry: Option<String>,
    },
    /// Ask a question of the current analysis. Answered **after** every
    /// edit queued ahead of it, so it never sees stale text.
    Query {
        kind: QueryKind,
        /// A one-shot reply channel, so no request-id bookkeeping is needed
        /// on either side.
        reply: async_channel::Sender<QueryResult>,
    },
    /// The full text of one file, as the editor now holds it. For the
    /// project's `brink.toml` (`Opened::config`) this re-applies the config
    /// rather than updating a source — see [`ConfigState`].
    Edit {
        path: String,
        text: String,
        /// Echoed back on the resulting [`Analyzed`] so the UI can tell how
        /// far behind an arriving result is.
        revision: u64,
    },
    /// A file was created or renamed INTO the project: analyse it under
    /// this path from now on.
    ///
    /// Distinct from [`Request::Edit`], which is the text of a file the
    /// session already knows — `update_source` would create the file
    /// silently there, and a typo'd path would become a phantom source
    /// nobody could see. Here creating one IS the point, so it is said
    /// out loud.
    AddFile { path: String, text: String },
    /// Adopt `path` as the project's `brink.toml` — a project that had
    /// none until the studio wrote one. Distinct from [`Request::Edit`],
    /// which only re-applies the config the session already knows: a
    /// project with no config path treats every write as an artifact,
    /// which is where a newly created `brink.toml` went before this.
    SetConfig { path: String, text: String },
    /// A file left the project: forget it. A rename is a `RemoveFile`
    /// then an `AddFile`, in that order.
    RemoveFile { path: String },
    /// A file the config reads (an artifact) is gone from disk: drop what
    /// the worker held for it and apply the config again, which now finds
    /// it missing. Not a `RemoveFile`, which is about sources.
    ArtifactRemoved { path: String },
    /// The app's prose options — today the grammar checked while typing
    /// (`AppSettings.prose_grammar`). Kept across `Open`: they belong to
    /// this machine, not to the project. Changes no text, so it produces
    /// no analysis; the editors ask for their prose again themselves.
    SetProseOptions { grammar: crate::prose::Grammar },
    /// "Check Grammar with Apple Intelligence" over the prose that the
    /// selection `start..end` (bytes of `path`) touches. Answered with
    /// [`Response::GrammarChecked`] — at once when there is nothing to
    /// ask, otherwise seconds later, when the model has read all of it.
    CheckGrammar { path: String, start: u32, end: u32 },
    /// Drive the play session — see [`crate::play`]. Answered after the
    /// queries of the same drain, against the same text.
    Play {
        command: PlayCommand,
        reply: async_channel::Sender<PlayOutcome>,
    },
}

/// What the worker sends back. Plain data only.
#[derive(Debug)]
pub enum Response {
    Opened(Box<Result<Opened, String>>),
    Analyzed(Box<Analyzed>),
    /// How a [`Request::CheckGrammar`] ended. Its findings are already in
    /// the path's prose lints; the editors over it ask for them again.
    GrammarChecked {
        path: String,
        outcome: crate::prose::ModelCheck,
    },
}

/// A freshly loaded project.
#[derive(Debug)]
pub struct Opened {
    pub root: PathBuf,
    /// Root-relative, forward-slashed, sorted — the compiler's key
    /// convention. The author's files only; the mounted stdlib is not
    /// listed, because it is not theirs to open, rename or delete.
    pub files: Vec<String>,
    /// Initial text for each entry in `files`, same order.
    pub sources: Vec<String>,
    /// Each file's outline (its scopes), same order — what the pinned
    /// structure lines are drawn from. Per-file syntax, no analysis, so it
    /// comes with the files: the manuscript shows its pins from its first
    /// frame rather than fading them in once a query has waited out the
    /// first analysis.
    pub outlines: Vec<Vec<crate::query::Scope>>,
    /// `[project] entry` from `brink.toml`, if one was found.
    pub entry: Option<String>,
    /// `[project] name` from `brink.toml`, if one was found and sets it.
    pub name: Option<String>,
    /// `[cast]` from `brink.toml`: the Player's per-speaker colours.
    pub cast: Vec<brink_project_config::CastMember>,
    /// Config-file warnings, already prefixed with their source.
    pub warnings: Vec<String>,
    /// Files the config POINTS AT and the session never sees as
    /// documents — `dialect.json` above all. Root-relative key and text,
    /// read while the config was applied. The mirror holds them like the
    /// config: editable, saveable, and listed in the Binder, but never in
    /// `files`, because they are not sources.
    pub artifacts: Vec<(String, String)>,
    /// Every file the config tried to read, sorted — `artifacts`' keys plus
    /// the ones that were not there (a host manifest the host has not
    /// generated yet). The watcher follows these, so a file appearing,
    /// changing or vanishing on disk applies the config again (#3666).
    pub config_reads: Vec<String>,
    /// The project's `brink.toml`, if it has one — a file the mirror holds
    /// in the shared buffer like any other, so Settings' Project sections
    /// and a raw editor over it are views of one text. Not in `files`: it
    /// is not a source, and the manuscript and search must not read it as
    /// one.
    pub config: Option<ConfigFile>,
    pub elapsed_ms: f64,
}

/// The project's config file as loaded: its root-relative key and text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigFile {
    pub path: String,
    pub text: String,
}

/// One `[project] drafts` glob and what it currently matches — the
/// session's `DraftGlobReport` row, as plain data. Ruled 2026-08-29: the
/// split between "drafts" and "matched but the story still reaches it" has
/// one implementation, the session's, and the UI shows it rather than
/// recomputing it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DraftGlob {
    pub glob: String,
    /// Matched, and outside the compile closure — drafts.
    pub drafts: Vec<String>,
    /// Matched, but the entry still reaches them, so not drafts.
    pub in_story: Vec<String>,
}

/// The result of one analysis pass.
#[derive(Debug, Default)]
pub struct Analyzed {
    /// The highest [`Request::Edit`] revision folded into this pass.
    pub revision: u64,
    /// Keyed by root-relative path. Absent means "no diagnostics".
    pub diagnostics: BTreeMap<String, Vec<Diagnostic>>,
    /// The identity join the token classifiers refine `IDENT` with. This is
    /// the only thing the UI is ever allowed to render stale, and staleness
    /// costs *refinement* alone — an identifier not yet known to name a
    /// knot. Structure is decidable from syntax and never comes from here.
    pub kinds: BTreeMap<String, Kinds>,
    /// Dialect-classified lines per file — the cue/parenthetical/dialogue
    /// styling the studio paints (`brink_gpui_model::cues`). Empty for a
    /// project with no `[dialogue]` dialect, which is the common case and
    /// costs nothing: the classification only exists where a dialect
    /// registered one.
    pub cues: BTreeMap<String, Vec<CueLine>>,
    /// Each file's prose as Writing mode's Read view reads it, as byte
    /// ranges — what it keeps at full strength (`crate::prose::read_ranges`:
    /// the prose checker's cut, plus convention-claimed lines). Every file
    /// the author owns, std excluded; a file with no prose is absent.
    pub prose: BTreeMap<String, Vec<(u32, u32)>>,
    /// `[project] drafts` resolved against the compile closure.
    pub drafts: Vec<String>,
    /// The compile closure — the files the story actually reaches. A file
    /// the project holds but this omits is on disk and not in the story,
    /// which absent diagnostics look exactly like, so the Binder says so.
    pub closure: Vec<String>,
    /// `[project] entry` as the config currently applied resolves it. Rides
    /// every analysis because an edit to `brink.toml` can move it.
    pub entry: Option<String>,
    /// `[project] name` as the config currently applied sets it. Rides
    /// every analysis for the same reason `entry` does.
    pub name: Option<String>,
    /// `[cast]` as the config currently applied sets it.
    pub cast: Vec<brink_project_config::CastMember>,
    /// The applied config's warnings, unprefixed. Also reported as
    /// `diagnostics` rows under the config's own path.
    pub config_warnings: Vec<String>,
    /// Per-glob attribution for the Drafts setting, in the author's order.
    pub draft_globs: Vec<DraftGlob>,
    /// Whether `draft_globs` means anything yet: false until a compile
    /// closure exists, when every list is empty and "matches nothing" would
    /// be the wrong reading.
    pub drafts_known: bool,
    /// The resolved `[dialogue]` dialect, or `None` when the config
    /// declares none (or it failed — see `dialogue_error`).
    pub dialogue: Option<brink_ir::DialogueDialect>,
    /// Why `[dialogue]` did not resolve, if it did not.
    pub dialogue_error: Option<String>,
    /// `[project] indent`, with the default applied: the width the editors
    /// indent by, as the formatter does (decision log, "Indent size becomes
    /// configurable, and everything that indents reads the same setting").
    pub indent: u8,
    /// [`Opened::config_reads`] as the config now applied has them: an
    /// edit to `brink.toml` can name a different manifest.
    pub config_reads: Vec<String>,
    pub elapsed_ms: f64,
}

/// What the loaded `brink.toml` resolved to, kept on the worker across
/// edits so the next re-application and the next analysis can report it.
///
/// **Edits re-apply the whole file.** `IdeSession::apply_project_config`
/// follows the "unset means untouched" convention — a key absent from the
/// config leaves the session's current value alone — which is right for a
/// one-shot load and wrong for an editor, where deleting `drafts = [...]`
/// must stop marking drafts. So a re-application first returns the session
/// to its defaults (`clear_project_config`, the dialect, the type policy)
/// and then applies the file as if for the first time.
///
/// **A malformed file keeps the last good config applied.** The author is
/// typing; every intermediate state of a raw edit is invalid TOML, and
/// tearing the applied config down on each of them would blank the entry,
/// empty the closure, and mark every file "not in the story" mid-keystroke.
/// The error is reported as an Error diagnostic on the config's own path
/// (the studio's #3391 shape) and clears with the next parse that succeeds.
#[derive(Debug, Default)]
pub struct ConfigState {
    root: PathBuf,
    /// Root-relative key of the config file, if the project has one.
    path: Option<String>,
    /// The config text as last applied (or last attempted).
    text: String,
    /// Project files the mirror holds that are neither sources nor the
    /// config — the `[dialogue]` artifact (`dialect.json`) above all. The
    /// session never sees them as documents; the config's reader serves
    /// them from here (an unsaved edit wins) and then from the disk.
    artifacts: BTreeMap<String, String>,
    /// The entry in force: [`Self::explicit_entry`] when there is one,
    /// otherwise the config's `[project] entry`.
    entry: Option<String>,
    /// The entry a human opened the project by (the story-file door).
    /// Survives every re-application of the config.
    explicit_entry: Option<String>,
    /// `[project] name` as applied — what the studio calls the project.
    name: Option<String>,
    /// `[cast]` as applied — the Player's per-speaker colours.
    cast: Vec<brink_project_config::CastMember>,
    /// The applied config's warnings, unprefixed.
    warnings: Vec<String>,
    /// The current text's parse error, if it has one: its byte span in
    /// the text (when the parser knows one) and its message.
    error: Option<(Option<Range<usize>>, String)>,
    /// Artifact keys the config's reader actually asked for, learned by
    /// watching the reads rather than by re-deriving which keys a
    /// `[dialogue]` table might name — the config crate decides that, and
    /// a second guess here would drift from it.
    read_artifacts: BTreeSet<String>,
    /// `[prose]` as applied: whether checking runs, in which English, and
    /// the author's own word list. Kept beside the entry rather than read
    /// back out of the text, so the check sees the config that is applied
    /// and not one being typed.
    prose: Option<ProseState>,
}

/// The `[prose]` table, as the checker needs it.
#[derive(Debug, Clone, Default)]
pub struct ProseState {
    pub enable: bool,
    pub dialect: Option<String>,
    pub dictionary: Vec<String>,
}

impl ConfigState {
    /// `[prose] enable`, defaulting to ON — a project that has said
    /// nothing wants its prose checked.
    #[must_use]
    pub fn prose_enabled(&self) -> bool {
        self.prose.as_ref().is_none_or(|p| p.enable)
    }

    /// `[prose] dialect` as written, or `None` for the default.
    #[must_use]
    pub fn prose_dialect(&self) -> Option<&str> {
        self.prose.as_ref().and_then(|p| p.dialect.as_deref())
    }

    /// `[prose] dictionary` — the author's own word list.
    #[must_use]
    pub fn prose_dictionary(&self) -> &[String] {
        self.prose.as_ref().map_or(&[], |p| p.dictionary.as_slice())
    }

    #[must_use]
    pub fn path(&self) -> Option<&str> {
        self.path.as_deref()
    }

    #[must_use]
    pub fn entry(&self) -> Option<&str> {
        self.entry.as_deref()
    }

    /// The error the current text parses to, if any.
    #[must_use]
    pub fn error(&self) -> Option<&str> {
        self.error.as_ref().map(|(_, message)| message.as_str())
    }

    /// The config's diagnostics for the Problems panel: the parse error as
    /// an Error (at its span), each warning as a Warning at the file's
    /// start. Empty when there is nothing to say.
    fn diagnostics(&self) -> Vec<Diagnostic> {
        let mut rows = Vec::new();
        if let Some((span, message)) = &self.error {
            let (start, end) = span
                .clone()
                .map_or((0, 0), |r| (offset_u32(r.start), offset_u32(r.end)));
            rows.push(Diagnostic {
                start,
                end,
                severity: Severity::Error,
                code: CONFIG_CODE.to_owned(),
                message: message.clone(),
            });
        }
        rows.extend(self.warnings.iter().map(|w| Diagnostic {
            start: 0,
            end: 0,
            severity: Severity::Warning,
            code: CONFIG_CODE.to_owned(),
            message: w.clone(),
        }));
        rows
    }
}

/// The code a `brink.toml` problem carries. Not a compiler code: the
/// config has none, and a row needs one to sort and to say what it is.
pub const CONFIG_CODE: &str = "CONFIG";

fn offset_u32(offset: usize) -> u32 {
    u32::try_from(offset).unwrap_or(u32::MAX)
}

/// A handle on the worker thread. Dropping it closes the request channel,
/// which ends the loop and drops the session.
pub struct Worker {
    requests: async_channel::Sender<Request>,
    responses: async_channel::Receiver<Response>,
}

impl Worker {
    /// Start the worker. The thread is detached: it ends when `self` drops
    /// and the request channel closes.
    #[must_use]
    pub fn spawn() -> Self {
        let (req_tx, req_rx) = async_channel::unbounded::<Request>();
        let (res_tx, res_rx) = async_channel::unbounded::<Response>();
        std::thread::Builder::new()
            .name("brink-analysis".to_owned())
            .spawn(move || run(&req_rx, &res_tx))
            .expect("spawning the analysis worker");
        Self {
            requests: req_tx,
            responses: res_rx,
        }
    }

    /// Queue a request. Never blocks (the channel is unbounded); fails only
    /// once the worker is gone, which is not an error worth surfacing.
    pub fn send(&self, request: Request) {
        let _ = self.requests.send_blocking(request);
    }

    /// The response stream, for the UI to drive from `cx.spawn`.
    #[must_use]
    pub fn responses(&self) -> async_channel::Receiver<Response> {
        self.responses.clone()
    }
}

/// A fresh session that has the stdlib while there is a `.brink` file.
fn session_with_stdlib() -> IdeSession {
    let mut session = IdeSession::new();
    session.set_library(brink_environment::stdlib_library(None));
    session
}

fn run(requests: &async_channel::Receiver<Request>, responses: &async_channel::Sender<Response>) {
    let mut session = session_with_stdlib();
    let mut config = ConfigState::default();
    let mut revision = 0_u64;
    // The author's file keys, for the play session's entry stand-in rule.
    let mut files: Vec<String> = Vec::new();
    // The play session, the breakpoint marks that outlive it, and what a
    // fault left behind — see [`PlaySlot`].
    let mut play = PlaySlot::default();
    // The app's prose options, which outlive any one project.
    let mut grammar = crate::prose::Grammar::default();
    // The prose checkers, on a thread of their own so a spell check never
    // holds up a query (decision log 2026-12-04). It ends with this loop.
    let prose = crate::prose::thread::ProseThread::spawn(responses.clone());

    while let Ok(first) = requests.recv_blocking() {
        // Drain what is already queued. See the module doc: this declines
        // superseded work, it does not delay live work.
        let mut batch = vec![first];
        while let Ok(next) = requests.try_recv() {
            batch.push(next);
        }

        let mut reopened = None;
        let mut edited = false;
        let mut queries = Vec::new();
        let mut plays = Vec::new();
        let mut grammar_checks = Vec::new();
        for request in batch {
            match request {
                Request::Query { kind, reply } => queries.push((kind, reply)),
                Request::Play { command, reply } => plays.push((command, reply)),
                Request::Open { root, entry } => {
                    session = session_with_stdlib();
                    config = ConfigState::default();
                    play = PlaySlot::default();
                    prose.send(crate::prose::thread::Job::Reset);
                    files.clear();
                    let opened = match open(&mut session, root, entry) {
                        Ok((opened, state)) => {
                            config = state;
                            Ok(opened)
                        }
                        Err(e) => {
                            // Leave the session empty rather than half-loaded.
                            session = session_with_stdlib();
                            Err(e)
                        }
                    };
                    reopened = Some(opened);
                }
                Request::Edit {
                    path,
                    text,
                    revision: rev,
                } => {
                    if config.path.as_deref() == Some(path.as_str()) {
                        apply_config_text(&mut session, &mut config, &text);
                    } else if session.file_id(&path).is_some() {
                        session.update_source(&path, text);
                    } else {
                        // Not a source: an artifact the config may point
                        // at, so the config is applied again with it.
                        config.artifacts.insert(path, text);
                        let current = config.text.clone();
                        apply_config_text(&mut session, &mut config, &current);
                    }
                    revision = revision.max(rev);
                    edited = true;
                }
                Request::AddFile { path, text } => {
                    session.update_source(&path, text);
                    if !files.contains(&path) {
                        files.push(path);
                        // The file list is the order every surface reads —
                        // keep it sorted rather than "whenever it was
                        // made", which would put a new file last forever.
                        files.sort();
                    }
                    edited = true;
                }
                Request::SetConfig { path, text } => {
                    config.path = Some(path);
                    let current = text.clone();
                    apply_config_text(&mut session, &mut config, &current);
                    edited = true;
                }
                Request::RemoveFile { path } => {
                    session.remove_file(&path);
                    files.retain(|f| f != &path);
                    edited = true;
                }
                Request::ArtifactRemoved { path } => {
                    config.artifacts.remove(&path);
                    let current = config.text.clone();
                    apply_config_text(&mut session, &mut config, &current);
                    edited = true;
                }
                Request::SetProseOptions { grammar: chosen } => grammar = chosen,
                Request::CheckGrammar { path, start, end } => {
                    grammar_checks.push((path, start, end));
                }
            }
        }

        let mut usable = true;
        let mut opened_ok = false;
        if let Some(opened) = reopened {
            usable = opened.is_ok();
            opened_ok = usable;
            if let Ok(opened) = &opened {
                files.clone_from(&opened.files);
            }
            if responses
                .send_blocking(Response::Opened(Box::new(opened)))
                .is_err()
            {
                return;
            }
            // The compile that names the entry, after the files have gone:
            // the studio lays them out meanwhile, rather than showing
            // nothing until a compile it has no use for yet has run.
            if opened_ok {
                finish_open(&mut session, &config);
            }
        }

        // Only a real change produces an `Analyzed`. A drain carrying
        // nothing but queries must not emit one: `analyze` is memoized and
        // so nearly free, but the UI would repaint diagnostics on every
        // hover.
        if usable && (edited || opened_ok) {
            let analyzed = analyze(&mut session, &config, revision);
            if responses
                .send_blocking(Response::Analyzed(Box::new(analyzed)))
                .is_err()
            {
                return;
            }
        }

        // Queries last, so they read the analysis the same drain produced.
        for (kind, reply) in queries {
            // A prose check is handed to the prose thread, which answers
            // `reply` itself; the queries after it do not wait for it.
            if usable
                && config.prose_enabled()
                && let QueryKind::Prose { path } = &kind
                && let Some(text) = crate::prose::ProseText::of(&session, path)
            {
                prose.send(crate::prose::thread::Job::Check {
                    text,
                    dictionary: crate::prose::project_dictionary(
                        &session,
                        config.prose_dictionary(),
                    ),
                    dialect: config.prose_dialect().map(str::to_owned),
                    grammar,
                    reply,
                });
                continue;
            }
            let result = if !usable {
                QueryResult::Unavailable
            } else if matches!(kind, QueryKind::Program) {
                // Needs the entry and the file list, which only the loop
                // holds — so it is answered here, not in `query::answer`.
                QueryResult::Program(Box::new(crate::program::report(
                    &mut session,
                    config.entry.as_deref(),
                    &files,
                )))
            } else if matches!(kind, QueryKind::Prose { .. }) {
                // Prose checking is off, or the file is not in the session:
                // nothing to report.
                QueryResult::Prose(Vec::new())
            } else if matches!(kind, QueryKind::StoryGraph) {
                // Same reason as `Program`: the entry and the file list
                // live in this loop.
                QueryResult::StoryGraph(Box::new(crate::graph::report(
                    &session,
                    config.entry.as_deref(),
                    &files,
                )))
            } else if matches!(kind, QueryKind::CompiledOutput) {
                // Same reason as `Program`, and the same memoized compile.
                QueryResult::CompiledOutput(Box::new(crate::compiled::output(
                    &mut session,
                    config.entry.as_deref(),
                    &files,
                )))
            } else {
                crate::query::answer(&mut session, &kind)
            };
            // A dropped receiver just means the asker moved on.
            let _ = reply.send_blocking(result);
        }

        // Model checks after the queries, so a new one reads the text this
        // drain left. The prose thread runs them; the response that ends one
        // is what tells the editors to ask for their lints again.
        for (path, start, end) in grammar_checks {
            let outcome = if !usable {
                Some(crate::prose::ModelCheck::NoProse)
            } else if !config.prose_enabled() {
                Some(crate::prose::ModelCheck::ProseOff)
            } else if let Some(text) = crate::prose::ProseText::of(&session, &path) {
                prose.send(crate::prose::thread::Job::CheckGrammar {
                    texts: text.touched(start, end),
                    path,
                    dictionary: crate::prose::project_dictionary(
                        &session,
                        config.prose_dictionary(),
                    ),
                    dialect: config.prose_dialect().map(str::to_owned),
                });
                continue;
            } else {
                // A file the session does not have holds no prose.
                Some(crate::prose::ModelCheck::NoProse)
            };
            if let Some(outcome) = outcome
                && responses
                    .send_blocking(Response::GrammarChecked { path, outcome })
                    .is_err()
            {
                return;
            }
        }

        // The play session last: a start compiles what the edits above
        // produced.
        for (command, reply) in plays {
            let outcome = if usable {
                crate::play::run(
                    &mut session,
                    config.entry.as_deref(),
                    &files,
                    &mut play,
                    command,
                )
            } else {
                PlayOutcome::unavailable()
            };
            let _ = reply.send_blocking(outcome);
        }
    }
}

/// Load every source file under `root`, then apply its `brink.toml`.
fn open(
    session: &mut IdeSession,
    root: PathBuf,
    explicit_entry: Option<String>,
) -> Result<(Opened, ConfigState), String> {
    let started = Instant::now();

    let mut files = Vec::new();
    collect_sources(&root, &root, &mut files);
    files.sort();
    if files.is_empty() {
        return Err(format!("no .brink or .ink files under {}", root.display()));
    }

    let mut sources = Vec::with_capacity(files.len());
    for key in &files {
        let text =
            std::fs::read_to_string(root.join(key)).map_err(|e| format!("reading {key}: {e}"))?;
        session.update_source(key, text.clone());
        sources.push(text);
    }

    if let Some(entry) = &explicit_entry
        && !files.contains(entry)
    {
        return Err(format!(
            "{entry} is not a story file under {}",
            root.display()
        ));
    }
    // No analysis and no compile here: `Opened` carries only what was read,
    // and is sent as soon as it is. A large project's first analysis takes
    // a second or more, and the studio used to show nothing of the project
    // — no files, no remembered place — until it had run. The run loop
    // analyzes right after sending it, and [`finish_open`] compiles the
    // entry first.
    let (config, state) = load_config(session, &root, &files, explicit_entry);

    // What the config pointed at, so the mirror can hold it and the
    // Binder can list it. Read from disk here rather than remembered from
    // the reader: the reader may have served an unsaved edit, and on
    // OPEN there is no such thing yet.
    let artifacts: Vec<(String, String)> = state
        .read_artifacts
        .iter()
        .filter_map(|key| {
            std::fs::read_to_string(root.join(key))
                .ok()
                .map(|text| (key.clone(), text))
        })
        .collect();

    let warnings = state
        .error
        .iter()
        .map(|(_, message)| message.clone())
        .chain(state.warnings.iter().cloned())
        .map(|w| format!("{}: {w}", state.path.as_deref().unwrap_or("brink.toml")))
        .collect();
    let outlines = files
        .iter()
        .map(|key| crate::query::scopes(session, key).unwrap_or_default())
        .collect();
    Ok((
        Opened {
            root,
            files,
            sources,
            outlines,
            entry: state.entry.clone(),
            name: state.name.clone(),
            cast: state.cast.clone(),
            warnings,
            artifacts,
            config_reads: state.read_artifacts.iter().cloned().collect(),
            config,
            elapsed_ms: started.elapsed().as_secs_f64() * 1e3,
        },
        state,
    ))
}

/// Establish the compile closure by naming the entry.
///
/// `refresh_analysis` alone never sets one, and `compilation_closure` is
/// "empty when no entry is set" — so without this every draft query returns
/// nothing at all, indistinguishable from a project with no drafts. The
/// entry is a db *input*: setting it once here keeps the closure live and
/// recomputing as `INCLUDE`s change, so this does not belong on the
/// per-keystroke path.
///
/// A project whose `brink.toml` names no entry gets no closure, and
/// `DraftGlobReport::compiled` reports that honestly rather than guessing at
/// one.
fn set_compile_entry(session: &mut IdeSession, entry: Option<&str>) {
    let Some(entry) = entry else {
        return;
    };
    let options = session.db().analysis_options().clone();
    if let Err(e) = session.compile(entry, &options) {
        // Not fatal: analysis stands, only the closure-derived surfaces
        // (drafts, "not in the story" marks) go quiet.
        eprintln!("warning: [project] entry {entry:?}: {e}");
    }
}

/// What opening leaves to after `Opened` is sent: the compile that names
/// the entry, so the compile closure (drafts, "not in the story") is live.
fn finish_open(session: &mut IdeSession, state: &ConfigState) {
    set_compile_entry(session, state.entry.as_deref());
}

/// Discover `brink.toml`, read it, and apply it — all but the entry's
/// compile, which [`finish_open`] runs once `Opened` has gone.
///
/// Discovery is the shared session-level road (decision log 2026-09-04,
/// "Both studio consumers sit on the same layer"), not the analyzer-level
/// `AnalysisOptions::apply_project_config` the spike reached for — that one
/// resolves `[lints]` and `[conventions]` and nothing else, so `[project]
/// entry`, `drafts`, `[prose]`, `[fix]` and `[dialogue]` were all silently
/// dropped.
fn load_config(
    session: &mut IdeSession,
    root: &Path,
    files: &[String],
    explicit_entry: Option<String>,
) -> (Option<ConfigFile>, ConfigState) {
    let mut state = ConfigState {
        root: root.to_path_buf(),
        entry: explicit_entry.clone(),
        explicit_entry,
        ..ConfigState::default()
    };
    let tree = brink_driver::RealFs::new(root);
    let from = state.explicit_entry.as_deref().unwrap_or(&files[0]);
    let Ok(Some(key)) = brink_project_config::discover_from_entry_in_tree(&tree, from) else {
        // No config: an explicit entry is still an entry, which
        // `finish_open` compiles. Without it a project opened by its story
        // file would have no compile closure — the configless state #3010
        // diagnosed.
        return (None, state);
    };
    let Ok(text) = std::fs::read_to_string(root.join(&key)) else {
        state.error = Some((None, "could not be read".to_owned()));
        return (None, state);
    };
    state.path = Some(key.clone());
    apply_config_text_with(session, &mut state, &text, false);
    (Some(ConfigFile { path: key, text }), state)
}

/// Apply `text` as the project's `brink.toml` — on load and on every edit
/// to it. See [`ConfigState`] for the two rules: whole-file semantics, and
/// a malformed text keeping the last good config.
fn apply_config_text(session: &mut IdeSession, state: &mut ConfigState, text: &str) {
    apply_config_text_with(session, state, text, true);
}

/// [`apply_config_text`], with the entry's compile left to the caller when
/// `compile` is false — opening, which runs it after `Opened` is sent.
fn apply_config_text_with(
    session: &mut IdeSession,
    state: &mut ConfigState,
    text: &str,
    compile: bool,
) {
    let Some(path) = state.path.clone() else {
        return;
    };
    state.text = text.to_owned();
    match brink_project_config::parse_str_at(path.clone(), text) {
        Ok((config, parsed)) => {
            let mut warnings: Vec<String> = parsed.into_iter().map(|w| w.0).collect();
            let config_dir = path.rsplit_once('/').map_or("", |(dir, _)| dir).to_owned();
            // Back to defaults first, so a key deleted from the file stops
            // applying. The dialect and the type policy are resolved here
            // wholesale (`apply_project_config`'s own "explicit" tier keeps
            // whatever the session already had, which is the one-shot
            // convention this is not).
            session.clear_project_config();
            let dialect = config.dialect.unwrap_or_default();
            session.set_language_dialect(dialect);
            session.set_type_policy(brink_db::resolve_type_policy(dialect, config.types));
            let root = state.root.clone();
            let artifacts = state.artifacts.clone();
            let asked: RefCell<BTreeSet<String>> = RefCell::new(BTreeSet::new());
            let read_file = |key: &str| -> Option<String> {
                asked.borrow_mut().insert(key.to_owned());
                artifacts
                    .get(key)
                    .cloned()
                    .or_else(|| std::fs::read_to_string(root.join(key)).ok())
            };
            warnings.extend(session.apply_project_config_with_reader(
                &config,
                true,
                true,
                Some(&config_dir),
                &read_file,
            ));
            // The session reads `[lints]` but leaves it to the host to apply,
            // which may have settings of its own to put on top.
            session.set_lint_policy(session.file_lint_policy().clone());
            // The host manifest `[host] manifest` names (#3666) is loaded
            // inside `apply_project_config_with_reader` above, through this
            // same reader — so an unsaved edit to it, or the host rewriting
            // it on disk, applies here — into the session's config slot,
            // which a registered manifest would outrank (#3671). A manifest
            // that cannot be loaded is among `warnings`.
            state.entry = state
                .explicit_entry
                .clone()
                .or_else(|| config.entry.clone());
            state.name.clone_from(&config.name);
            state.cast.clone_from(&config.cast);
            state.prose = Some(ProseState {
                // Unset means on: a project that has said nothing about
                // prose still wants its prose checked.
                enable: config.prose_enable.unwrap_or(true),
                dialect: config.prose_dialect.map(|d| d.as_str().to_owned()),
                dictionary: config.prose_dictionary.clone(),
            });
            state.read_artifacts = asked.into_inner();
            state.warnings = warnings;
            state.error = None;
            if compile {
                set_compile_entry(session, state.entry.as_deref());
            }
        }
        Err(e) => {
            // One line: `toml`'s `Display` renders a caret-annotated
            // excerpt, which a Problems row has no room for and the
            // editor already shows.
            let message = match &e {
                brink_project_config::ConfigError::Toml { source, .. } => {
                    source.message().to_owned()
                }
                other => other.to_string(),
            };
            state.error = Some((e.span(), message));
        }
    }
}

/// Re-establish analysis and project everything the UI mirrors.
fn analyze(session: &mut IdeSession, config: &ConfigState, revision: u64) -> Analyzed {
    let started = Instant::now();
    session.refresh_analysis();

    let mut kinds: BTreeMap<String, Kinds> = BTreeMap::new();
    if let Some(analysis) = session.analysis() {
        // ONE pass over the resolutions, grouped by file. Calling
        // `build_resolution_index` per file would rescan the whole list each
        // time — O(files x resolutions), quadratic in project size.
        for rref in &analysis.resolutions {
            let Some(info) = analysis.index.symbols.get(&rref.target) else {
                continue;
            };
            if session.is_mounted_std(rref.file) {
                // Never painted, so never worth shipping — the same
                // exclusion the diagnostics loop below makes.
                continue;
            }
            let Some(path) = session.db().file_path(rref.file) else {
                continue;
            };
            kinds
                .entry(path.to_owned())
                .or_default()
                .insert(range_key(rref.range), info.kind);
        }
    }

    // Dialect-classified lines. Guarded on a registered dialect rather
    // than computed and found empty: `line_contexts` is a real pass per
    // file, and a project with no `[dialogue]` has nothing for it to find.
    let mut cues: BTreeMap<String, Vec<CueLine>> = BTreeMap::new();
    if session.dialect().is_some() {
        for id in session.db().file_ids().collect::<Vec<_>>() {
            if session.is_mounted_std(id) {
                continue;
            }
            let Some(path) = session.db().file_path(id).map(str::to_owned) else {
                continue;
            };
            let lines = crate::cues::cue_lines(session, id);
            if !lines.is_empty() {
                cues.insert(path, lines);
            }
        }
    }

    // Prose ranges. The projection is salsa-memoized per segment, so an
    // unchanged file costs a lookup and an interval walk.
    let mut prose: BTreeMap<String, Vec<(u32, u32)>> = BTreeMap::new();
    for id in session.db().file_ids().collect::<Vec<_>>() {
        if session.is_mounted_std(id) {
            continue;
        }
        let (Some(path), Some(projection)) = (
            session.db().file_path(id).map(str::to_owned),
            session.projection(id),
        ) else {
            continue;
        };
        let ranges = crate::prose::read_ranges(&projection.spans);
        if !ranges.is_empty() {
            prose.insert(path, ranges);
        }
    }

    let lints = session.lint_policy().clone();
    let mut diagnostics: BTreeMap<String, Vec<Diagnostic>> = BTreeMap::new();
    for id in session.db().file_ids() {
        if session.is_mounted_std(id) {
            continue;
        }
        let Some(path) = session.db().file_path(id) else {
            continue;
        };
        let path = path.to_owned();
        // Suppressions FIRST, then severity. `db().diagnostics` is the raw
        // list: a `// brink-disable`/`brink-expect` directive withdraws a
        // diagnostic before any surface sees it, and reading the raw list
        // here is what made those directives do nothing in this studio —
        // the same defect the web's fix road already had and fixed
        // (`brink_ide::fix`'s own note). An `@[allow(…)]` scope rides
        // `HirFile::allow_scopes` and is folded in by `Suppressions`
        // itself, so this one call covers both channels.
        let raw: Vec<brink_ir::Diagnostic> = session.db().diagnostics(id).unwrap_or(&[]).to_vec();
        let raw = match (session.db().suppressions(id), session.db().source(id)) {
            (Some(suppressions), Some(source)) => {
                brink_ir::suppressions::apply_suppressions(id, source, raw, suppressions)
            }
            _ => raw,
        };
        let found: Vec<Diagnostic> = raw
            .iter()
            .filter_map(|d| {
                let severity = brink_db::effective_severity(d.code, &lints)?;
                Some(Diagnostic {
                    start: d.range.start().into(),
                    end: d.range.end().into(),
                    severity,
                    code: d.code.as_str().to_owned(),
                    message: d.message.clone(),
                })
            })
            .collect();
        if !found.is_empty() {
            diagnostics.insert(path, found);
        }
    }

    // The config's own problems, on the config's own path: the Problems
    // panel lists them beside the sources', and a click opens Settings.
    if let Some(path) = &config.path {
        let rows = config.diagnostics();
        if rows.is_empty() {
            diagnostics.remove(path);
        } else {
            diagnostics.insert(path.clone(), rows);
        }
    }

    let report = session.draft_glob_report();
    Analyzed {
        revision,
        diagnostics,
        kinds,
        cues,
        prose,
        drafts: session.draft_paths(),
        closure: session.compilation_closure_paths(),
        entry: config.entry.clone(),
        name: config.name.clone(),
        cast: config.cast.clone(),
        config_warnings: config.warnings.clone(),
        config_reads: config.read_artifacts.iter().cloned().collect(),
        draft_globs: report
            .globs
            .into_iter()
            .map(|g| DraftGlob {
                glob: g.glob,
                drafts: g.drafts,
                in_story: g.in_story,
            })
            .collect(),
        drafts_known: report.compiled,
        dialogue: session.project_settings().dialogue.clone(),
        dialogue_error: session.project_settings().dialogue_error.clone(),
        indent: session
            .project_settings()
            .indent
            .unwrap_or(brink_project_config::DEFAULT_INDENT),
        elapsed_ms: started.elapsed().as_secs_f64() * 1e3,
    }
}

fn is_ignored_dir(name: &str) -> bool {
    name.starts_with('.') || name == "target" || name == "node_modules"
}

fn collect_sources(dir: &Path, root: &Path, out: &mut Vec<String>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<_> = entries.filter_map(Result::ok).collect();
    entries.sort_by_key(std::fs::DirEntry::file_name);
    for entry in entries {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if path.is_dir() {
            if !is_ignored_dir(&name) {
                collect_sources(&path, root, out);
            }
            continue;
        }
        if Language::from_extension(&path).is_some()
            && let Ok(rel) = path.strip_prefix(root)
        {
            out.push(rel.to_string_lossy().replace('\\', "/"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A throwaway project tree, removed on drop.
    struct Tree(PathBuf);

    impl Tree {
        fn new(name: &str, files: &[(&str, &str)]) -> Self {
            let root = std::env::temp_dir().join(format!(
                "brink-gpui-{name}-{}-{:?}",
                std::process::id(),
                std::thread::current().id()
            ));
            let _ = std::fs::remove_dir_all(&root);
            for (path, text) in files {
                let full = root.join(path);
                std::fs::create_dir_all(full.parent().expect("a parent directory"))
                    .expect("creating the fixture directory");
                std::fs::write(&full, text).expect("writing a fixture file");
            }
            Self(root)
        }
    }

    impl Drop for Tree {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// Open synchronously, without the worker thread — the load path is what
    /// these assert, and a channel adds only flakiness.
    fn open_tree(tree: &Tree) -> (IdeSession, Opened) {
        let (session, opened, _) = open_tree_with_config(tree);
        (session, opened)
    }

    fn open_tree_with_config(tree: &Tree) -> (IdeSession, Opened, ConfigState) {
        let mut session = session_with_stdlib();
        let (opened, state) =
            open(&mut session, tree.0.clone(), None).expect("the fixture project must load");
        // As the run loop does once `Opened` is sent.
        finish_open(&mut session, &state);
        (session, opened, state)
    }

    /// Opening hands the files back before any compile or analysis: the
    /// studio lays the project out (and puts the author back where they
    /// were) at once, rather than after a large project's first analysis.
    /// The entry's compile follows in [`finish_open`].
    #[test]
    fn opening_hands_back_the_files_before_the_entry_is_compiled() {
        let tree = Tree::new(
            "prompt-open",
            &[
                ("brink.toml", "[project]\nentry = \"main.ink\"\n"),
                ("main.ink", "-> tale\n=== tale ===\nHello.\n-> DONE\n"),
            ],
        );
        let mut session = session_with_stdlib();
        let (opened, state) = open(&mut session, tree.0.clone(), None).expect("loads");
        assert_eq!(opened.files, ["main.ink"]);
        // And each file's outline with it, for the pinned lines.
        assert_eq!(opened.outlines.len(), 1);
        assert!(
            opened.outlines[0]
                .iter()
                .any(|s| s.kind == crate::query::ScopeKind::Knot),
            "{:?}",
            opened.outlines
        );
        assert_eq!(state.entry(), Some("main.ink"));
        assert!(
            session.compilation_closure_paths().is_empty(),
            "nothing compiled before Opened is sent"
        );
        finish_open(&mut session, &state);
        assert!(
            session
                .compilation_closure_paths()
                .contains(&"main.ink".to_owned())
        );
    }

    #[test]
    fn the_stdlib_is_mounted_but_is_not_one_of_the_authors_files() {
        let tree = Tree::new(
            "std",
            &[("main.brink", "flow main() {\n  Hello. -> END\n}\n")],
        );
        let (session, opened) = open_tree(&tree);

        let mounted: Vec<String> = session
            .mounted_std_ids()
            .filter_map(|id| session.db().file_path(id).map(str::to_owned))
            .collect();
        assert!(
            mounted.iter().any(|p| p.starts_with("std/")),
            "the stdlib must be mounted into the analysis universe; got {mounted:?}"
        );
        assert_eq!(
            opened.files,
            vec!["main.brink".to_owned()],
            "the mounted stdlib is not the author's file and must not be listed"
        );
    }

    #[test]
    fn brink_toml_supplies_entry_and_drafts() {
        // The spike applied `AnalysisOptions::apply_project_config`, which
        // resolves `[lints]`/`[conventions]` and silently drops everything
        // else. Both assertions below failed under it.
        let tree = Tree::new(
            "config",
            &[
                (
                    "brink.toml",
                    "[project]\nentry = \"start.ink\"\ndrafts = [\"notes/**\"]\n",
                ),
                ("start.ink", "Hello.\n-> DONE\n"),
                (
                    "notes/scratch.ink",
                    "=== scratch ===\nUnreached.\n-> DONE\n",
                ),
            ],
        );
        let (session, opened) = open_tree(&tree);

        assert_eq!(opened.entry.as_deref(), Some("start.ink"));
        assert_eq!(
            session.draft_globs(),
            ["notes/**"],
            "`[project] drafts` must reach the session"
        );
        assert_eq!(
            session.draft_paths(),
            vec!["notes/scratch.ink".to_owned()],
            "a glob match outside the compile closure is a draft"
        );
    }

    /// Drain until the next `Analyzed`, which is the only response an edit
    /// produces.
    fn next_analysis(worker: &Worker) -> Box<Analyzed> {
        loop {
            if let Response::Analyzed(analyzed) = next(worker) {
                return analyzed;
            }
        }
    }

    #[test]
    fn a_brink_disable_directive_withdraws_its_diagnostic() {
        // The comment channel reads FORWARD: the directive silences the
        // NEXT line. Reading the RAW diagnostics list here is what made
        // every `// brink-disable` in this studio do nothing.
        let tree = Tree::new(
            "suppress",
            &[("main.ink", "=== k ===\n* [Go] -> k\n-> DONE\n")],
        );
        let worker = drive(&tree);
        let before = next_analysis(&worker);
        let code = before
            .diagnostics
            .get("main.ink")
            .and_then(|d| d.first())
            .map(|d| d.code.clone())
            .expect("the unnamed once-only choice reports something");

        worker.send(Request::Edit {
            path: "main.ink".to_owned(),
            text: format!("=== k ===\n// brink-disable {code}\n* [Go] -> k\n-> DONE\n"),
            revision: 2,
        });
        let after = next_analysis(&worker);
        assert!(
            after
                .diagnostics
                .get("main.ink")
                .is_none_or(|d| d.iter().all(|d| d.code != code)),
            "the directive withdraws it, got {:?}",
            after.diagnostics.get("main.ink")
        );
    }

    #[test]
    fn analysis_reports_diagnostics_by_path_in_bytes() {
        let tree = Tree::new("diags", &[("main.ink", "Hello.\n-> nowhere\n")]);
        let (mut session, _) = open_tree(&tree);
        let analyzed = analyze(&mut session, &ConfigState::default(), 7);

        assert_eq!(analyzed.revision, 7, "the revision must round-trip");
        let found = analyzed
            .diagnostics
            .get("main.ink")
            .expect("an unresolved divert must be diagnosed");
        assert!(
            found.iter().any(|d| d.severity == Severity::Error),
            "got {found:?}"
        );
        let source = std::fs::read_to_string(tree.0.join("main.ink")).expect("the fixture");
        for d in found {
            assert!(
                usize::try_from(d.end).is_ok_and(|e| e <= source.len()),
                "byte offsets must index the file they came from: {d:?}"
            );
        }
    }

    #[test]
    fn an_edit_clears_the_diagnostic_it_caused() {
        let tree = Tree::new("edit", &[("main.ink", "Hello.\n-> nowhere\n")]);
        let (mut session, _) = open_tree(&tree);
        assert!(
            analyze(&mut session, &ConfigState::default(), 1)
                .diagnostics
                .contains_key("main.ink")
        );

        session.update_source("main.ink", "Hello.\n-> DONE\n".to_owned());
        let after = analyze(&mut session, &ConfigState::default(), 2);
        assert!(
            !after.diagnostics.contains_key("main.ink"),
            "fixing the divert must clear it; got {:?}",
            after.diagnostics
        );
        assert_eq!(after.revision, 2);
    }

    #[test]
    fn kinds_are_grouped_by_file_in_one_pass() {
        let tree = Tree::new(
            "kinds",
            &[
                ("main.ink", "INCLUDE greet.ink\n-> greet\n"),
                ("greet.ink", "=== greet ===\nHello.\n-> DONE\n"),
            ],
        );
        let (mut session, opened) = open_tree(&tree);
        assert_eq!(opened.files.len(), 2);
        let analyzed = analyze(&mut session, &ConfigState::default(), 1);
        assert!(
            analyzed.kinds.keys().all(|k| opened.files.contains(k)),
            "kinds must be keyed by the author's own root-relative paths, \
             with the mounted stdlib excluded: {:?}",
            analyzed.kinds.keys().collect::<Vec<_>>()
        );
        assert!(
            analyzed.kinds.contains_key("main.ink"),
            "the resolved divert must be keyed: {:?}",
            analyzed.kinds.keys().collect::<Vec<_>>()
        );
    }

    /// Drive the real worker thread, blocking on its channels.
    fn drive(tree: &Tree) -> Worker {
        drive_with_entry(tree, None)
    }

    /// [`drive`], opened through the story-file door with `entry`.
    fn drive_with_entry(tree: &Tree, entry: Option<&str>) -> Worker {
        let worker = Worker::spawn();
        worker.send(Request::Open {
            root: tree.0.clone(),
            entry: entry.map(ToOwned::to_owned),
        });
        worker
    }

    /// The analysis that follows an open.
    fn analyzed_after_open(worker: &Worker) -> Analyzed {
        let opened = next(worker);
        assert!(
            matches!(&opened, Response::Opened(o) if o.is_ok()),
            "the open must succeed: {opened:?}"
        );
        match next(worker) {
            Response::Analyzed(analyzed) => *analyzed,
            other => panic!("expected Analyzed, got {other:?}"),
        }
    }

    #[test]
    fn an_explicit_entry_beats_the_configs() {
        // The 2026-08-23 ruling: a human's explicit open is not a default.
        let tree = Tree::new(
            "explicit-beats-config",
            &[
                ("brink.toml", "[project]\nentry = \"main.ink\"\n"),
                ("main.ink", "Main.\n-> DONE\n"),
                ("side.ink", "Side.\n-> DONE\n"),
            ],
        );
        let analyzed = analyzed_after_open(&drive_with_entry(&tree, Some("side.ink")));
        assert_eq!(analyzed.entry.as_deref(), Some("side.ink"));
        assert_eq!(analyzed.closure, ["side.ink"]);
    }

    #[test]
    fn the_configs_cast_rides_the_open_and_every_analysis() {
        let tree = Tree::new(
            "cast",
            &[
                (
                    "brink.toml",
                    "[project]\nentry = \"main.ink\"\n\n[cast.Mara]\ncolor = \"#D97757\"\n",
                ),
                ("main.ink", "Main.\n-> DONE\n"),
            ],
        );
        let worker = drive(&tree);
        let Response::Opened(opened) = next(&worker) else {
            panic!("expected Opened first");
        };
        let opened = opened.expect("the open must succeed");
        assert_eq!(
            brink_project_config::cast_color(&opened.cast, "MARA"),
            Some("#d97757")
        );
        let Response::Analyzed(_) = next(&worker) else {
            panic!("expected Analyzed after the open");
        };
        worker.send(Request::Edit {
            path: "brink.toml".to_owned(),
            text: "[project]\nentry = \"main.ink\"\n\n[cast.Mara]\ncolor = \"#123456\"\n"
                .to_owned(),
            revision: 1,
        });
        let Response::Analyzed(analyzed) = next(&worker) else {
            panic!("expected Analyzed after the edit");
        };
        assert_eq!(
            brink_project_config::cast_color(&analyzed.cast, "mara"),
            Some("#123456"),
            "an edit recolours the speaker"
        );
    }

    #[test]
    fn the_configs_name_rides_the_open_and_every_analysis() {
        let tree = Tree::new(
            "named",
            &[
                (
                    "brink.toml",
                    "[project]\nname = \"Harbour Lights\"\nentry = \"main.ink\"\n",
                ),
                ("main.ink", "Main.\n-> DONE\n"),
            ],
        );
        let worker = drive(&tree);
        let Response::Opened(opened) = next(&worker) else {
            panic!("expected Opened first");
        };
        let opened = opened.expect("the open must succeed");
        assert_eq!(opened.name.as_deref(), Some("Harbour Lights"));
        let Response::Analyzed(analyzed) = next(&worker) else {
            panic!("expected Analyzed after the open");
        };
        assert_eq!(analyzed.name.as_deref(), Some("Harbour Lights"));

        // An edit to the config renames the project.
        let edit = |text: &str, revision| {
            worker.send(Request::Edit {
                path: "brink.toml".to_owned(),
                text: text.to_owned(),
                revision,
            });
            match next(&worker) {
                Response::Analyzed(analyzed) => analyzed.name,
                other => panic!("expected Analyzed, got {other:?}"),
            }
        };
        assert_eq!(
            edit("[project]\nname = \"Lanterns\"\nentry = \"main.ink\"\n", 1).as_deref(),
            Some("Lanterns")
        );
        // Text that does not parse keeps the last good config's name.
        assert_eq!(
            edit("[project]\nname = \"Lan", 2).as_deref(),
            Some("Lanterns")
        );
        // Deleting the key drops the name: the folder is the fallback again.
        assert_eq!(edit("[project]\nentry = \"main.ink\"\n", 3), None);
    }

    #[test]
    fn an_explicit_entry_with_no_config_still_compiles() {
        // Without it the configless project has no closure at all — the
        // silent state #3010 diagnosed.
        let tree = Tree::new("explicit-no-config", &[("story.ink", "Hi.\n-> DONE\n")]);
        let analyzed = analyzed_after_open(&drive_with_entry(&tree, Some("story.ink")));
        assert_eq!(analyzed.entry.as_deref(), Some("story.ink"));
        assert_eq!(analyzed.closure, ["story.ink"]);
    }

    #[test]
    fn an_explicit_entry_that_is_not_a_story_file_refuses_the_open() {
        let tree = Tree::new("explicit-missing", &[("story.ink", "Hi.\n-> DONE\n")]);
        let worker = drive_with_entry(&tree, Some("nope.ink"));
        assert!(matches!(next(&worker), Response::Opened(o) if o.is_err()));
    }

    fn next(worker: &Worker) -> Response {
        worker
            .responses()
            .recv_blocking()
            .expect("the worker must answer")
    }

    #[test]
    fn the_worker_answers_an_open_with_opened_then_analyzed() {
        let tree = Tree::new("thread", &[("main.ink", "Hello.\n-> DONE\n")]);
        let worker = drive(&tree);
        match next(&worker) {
            Response::Opened(opened) => {
                let opened = opened.expect("the fixture must load");
                assert_eq!(opened.files, vec!["main.ink".to_owned()]);
            }
            other => panic!("expected Opened first, got {other:?}"),
        }
        assert!(
            matches!(next(&worker), Response::Analyzed(_)),
            "an open must be followed by exactly one analysis"
        );
    }

    #[test]
    fn a_query_never_sees_text_older_than_the_edit_queued_before_it() {
        // The ordering claim the whole query design rests on: the channel is
        // FIFO and the worker drains a batch applying edits BEFORE answering
        // queries, so hover can never read the pre-keystroke source.
        let tree = Tree::new("order", &[("main.ink", "=== alpha ===\nHi.\n-> DONE\n")]);
        let worker = drive(&tree);
        let _ = next(&worker);
        let _ = next(&worker);

        worker.send(Request::Edit {
            path: "main.ink".to_owned(),
            text: "=== renamed ===\nHi.\n-> DONE\n".to_owned(),
            revision: 1,
        });
        let (tx, rx) = async_channel::bounded(1);
        worker.send(Request::Query {
            kind: QueryKind::DocumentSymbols {
                path: "main.ink".to_owned(),
            },
            reply: tx,
        });

        let result = rx.recv_blocking().expect("the query must be answered");
        let QueryResult::DocumentSymbols(symbols) = result else {
            panic!("expected symbols, got {result:?}");
        };
        assert_eq!(
            symbols.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(),
            ["renamed"],
            "the query must see the edit that was queued ahead of it"
        );
    }

    #[test]
    fn a_query_is_answered_while_a_prose_check_runs() {
        // Decision log 2026-12-04, "The GPUI studio checks prose on its own
        // thread" (#3730): a definition queued behind a spell check used to
        // wait for it, seconds on macOS, so a ⌘-click found no answer yet.
        // A long manuscript makes the check slow enough to still be running
        // when a query sent after it is answered.
        let prose: String = (0..150)
            .map(|i| format!("The lanturn {i} flickred in the hallway as the rain fell.\n"))
            .collect();
        let main = format!("-> far\n=== far ===\n{prose}-> DONE\n");
        let tree = Tree::new("prose_thread", &[("main.ink", main.as_str())]);
        let worker = drive(&tree);
        let _ = next(&worker);
        let _ = next(&worker);

        let (prose_tx, prose_rx) = async_channel::bounded(1);
        worker.send(Request::Query {
            kind: QueryKind::Prose {
                path: "main.ink".to_owned(),
            },
            reply: prose_tx,
        });
        let (tx, rx) = async_channel::bounded(1);
        worker.send(Request::Query {
            kind: QueryKind::Definition {
                path: "main.ink".to_owned(),
                offset: 4,
            },
            reply: tx,
        });

        let result = rx.recv_blocking().expect("the definition must be answered");
        assert!(
            prose_rx.is_empty(),
            "the definition was answered before the prose check finished"
        );
        let QueryResult::Definition(Some(loc)) = result else {
            panic!("expected a definition, got {result:?}");
        };
        assert_eq!(&main[loc.start as usize..loc.end as usize], "far");
        let QueryResult::Prose(lints) = prose_rx.recv_blocking().expect("answered") else {
            panic!("expected prose lints");
        };
        assert!(!lints.is_empty(), "the check still runs and reports");
    }

    #[test]
    fn a_query_alone_does_not_produce_an_analysis_response() {
        // Otherwise every hover would repaint the diagnostics.
        let tree = Tree::new("quiet", &[("main.ink", "Hello.\n-> DONE\n")]);
        let worker = drive(&tree);
        let _ = next(&worker);
        let _ = next(&worker);

        let (tx, rx) = async_channel::bounded(1);
        worker.send(Request::Query {
            kind: QueryKind::Hover {
                path: "main.ink".to_owned(),
                offset: 0,
            },
            reply: tx,
        });
        let _ = rx.recv_blocking().expect("the query must be answered");
        assert!(
            worker.responses().is_empty(),
            "a drain carrying only queries must emit no Analyzed"
        );
    }

    // ── Navigation queries (INVENTORY §0 item 1) ────────────────────

    use crate::query::{Fold, QueryKind, QueryResult, ReferenceKind, answer};

    const MAIN: &str = "INCLUDE greet.ink\nStart here.\n-> greet\n";
    // Sticky choices: a once-only choice without a label carries an
    // advisory (E157) before and after any rename, which would make "clean
    // afterwards" unfair to assert.
    const GREET: &str = "=== greet ===\nHello.\n+ [Again] -> greet\n+ [Stop] -> DONE\n- -> DONE\n";

    fn nav_tree(name: &str) -> Tree {
        Tree::new(name, &[("main.ink", MAIN), ("greet.ink", GREET)])
    }

    fn play(worker: &Worker, command: PlayCommand) -> PlayOutcome {
        let (reply, answer) = async_channel::bounded(1);
        worker.send(Request::Play { command, reply });
        answer.recv_blocking().expect("the worker answers")
    }

    /// Send `command`, then play on a line at a time until the story
    /// yields — a choice, an end, or anything but an ordinary line —
    /// folding every outcome's steps into one.
    fn play_turn(worker: &Worker, command: PlayCommand) -> PlayOutcome {
        let mut turn = play(worker, command);
        let mut lines = 0;
        while turn.error.is_none()
            && turn
                .stop
                .as_ref()
                .is_some_and(|s| s.kind == crate::play::StopKind::Line)
        {
            lines += 1;
            assert!(lines < 100, "a turn this long is a runaway");
            let next = play(worker, PlayCommand::Next);
            turn.steps.extend(next.steps);
            turn.stop = next.stop;
            turn.error = next.error;
        }
        turn
    }

    fn line_texts(outcome: &PlayOutcome) -> Vec<&str> {
        outcome
            .steps
            .iter()
            .filter_map(|s| match s {
                // The debug road's lines carry no trailing newline; the
                // production road's did. Compared without it.
                crate::play::PlayStep::Line { text, .. } => Some(text.trim_end_matches('\n')),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn program_report_reads_one_compile_three_ways() {
        use crate::program::ProgramStatus;
        let tree = Tree::new(
            "program",
            &[(
                "main.ink",
                "VAR torch = 3\nLIST moods = calm, (tense)\nEXTERNAL play_se(name)\n\
                 === greet ===\nHello {torch}.\n= wave\nBye.\n-> END\n",
            )],
        );
        let worker = drive(&tree);
        let (reply, answer) = async_channel::bounded(1);
        worker.send(Request::Query {
            kind: QueryKind::Program,
            reply,
        });
        let QueryResult::Program(report) = answer.recv_blocking().expect("answered") else {
            panic!("a program report");
        };
        assert_eq!(report.entry.as_deref(), Some("main.ink"));
        let ProgramStatus::Ready(program) = &report.status else {
            panic!("compiles clean: {report:?}");
        };
        let model = &program.model;
        // The LIST declares a global too — `moods` holds the list value.
        let globals: Vec<&str> = model.globals.iter().map(|g| g.name.as_str()).collect();
        assert!(globals.contains(&"torch"), "{globals:?}");
        assert!(globals.contains(&"moods"), "{globals:?}");
        assert_eq!(model.lists.len(), 1);
        assert_eq!(model.lists[0].items.len(), 2);
        assert_eq!(model.externals.len(), 1);
        let paths: Vec<&str> = model.knots.iter().map(|k| k.path.as_str()).collect();
        let greet = model
            .knots
            .iter()
            .find(|k| k.path == "greet")
            .unwrap_or_else(|| panic!("greet among {paths:?}"));
        assert_eq!(greet.children.len(), 1, "{paths:?}");
        assert!(!greet.disasm.is_empty());
        assert_eq!(paths, ["greet"], "only the author's knot");
        assert!(
            program
                .lines
                .scopes
                .iter()
                .any(|s| s.name.as_deref() == Some("greet")),
            "{:?}",
            program.lines.scopes
        );
        assert!(program.size.total > 0 && program.size.shipping <= program.size.total);
        assert!(!program.size.sections.is_empty());

        worker.send(Request::Edit {
            path: "main.ink".to_owned(),
            text: "-> nowhere\n".to_owned(),
            revision: 1,
        });
        let (reply, answer) = async_channel::bounded(1);
        worker.send(Request::Query {
            kind: QueryKind::Program,
            reply,
        });
        let QueryResult::Program(report) = answer.recv_blocking().expect("answered") else {
            panic!("a program report");
        };
        assert!(matches!(&report.status, ProgramStatus::Errors(e) if !e.is_empty()));
    }

    #[test]
    fn compiled_output_dumps_the_inkt_of_the_same_compile() {
        use crate::compiled::CompiledStatus;
        let tree = Tree::new(
            "inkt",
            &[(
                "main.ink",
                "VAR torch = 3\n=== greet ===\nHello {torch}.\n-> END\n",
            )],
        );
        let worker = drive(&tree);
        let (reply, answer) = async_channel::bounded(1);
        worker.send(Request::Query {
            kind: QueryKind::CompiledOutput,
            reply,
        });
        let QueryResult::CompiledOutput(report) = answer.recv_blocking().expect("answered") else {
            panic!("a compiled-output report");
        };
        assert_eq!(report.entry.as_deref(), Some("main.ink"));
        let CompiledStatus::Ready { text, bytes } = &report.status else {
            panic!("compiles clean: {report:?}");
        };
        // The `.inkt` grammar's own shape, not a pretty-print of ours: a
        // `(story` head, the global, and the knot by name.
        assert!(text.starts_with("(story"), "{text}");
        assert!(text.contains("torch"), "{text}");
        assert!(text.contains("greet"), "{text}");
        assert!(*bytes > 0, "the .inkb it was read from has a size");
    }

    #[test]
    fn compiled_output_reports_errors_rather_than_a_stale_dump() {
        use crate::compiled::CompiledStatus;
        let tree = Tree::new("inkt-bad", &[("main.ink", "-> nowhere\n")]);
        let worker = drive(&tree);
        let (reply, answer) = async_channel::bounded(1);
        worker.send(Request::Query {
            kind: QueryKind::CompiledOutput,
            reply,
        });
        let QueryResult::CompiledOutput(report) = answer.recv_blocking().expect("answered") else {
            panic!("a compiled-output report");
        };
        assert!(
            matches!(&report.status, CompiledStatus::Errors(e) if !e.is_empty()),
            "{report:?}"
        );
    }

    #[test]
    fn a_runtime_fault_names_its_site_and_leaves_its_state_readable() {
        use crate::play::PlayError;
        // The shape a real project tripped on: `LIST_COUNT` yields an Int,
        // and the switch it is fed to compares that Int against list
        // values. ink's own runtime rejects it too AND names the site —
        // `RUNTIME ERROR: 'story.ink' line 7: Can not call use ==
        // operation on Int and List`, checked against `tools/inkjs-oracle`
        // — so a message with no site is a parity gap, not a nicety.
        let tree = Tree::new(
            "fault",
            &[(
                "main.ink",
                "LIST Items = sword, shield\n\
                 -> start\n\
                 === function price(item)\n\
                 { item:\n\
                 - sword: ~ return 20\n\
                 - shield: ~ return 12\n\
                 }\n\
                 === start\n\
                 ~ temp item = LIST_COUNT((sword, shield))\n\
                 item is {item}.\n\
                 The price is {price(item)}.\n\
                 -> END\n",
            )],
        );
        let worker = drive(&tree);

        let started = play(&worker, PlayCommand::Start { at: None });
        // ⚠ DIVERGENCE (#3587), pinned rather than fixed. inkjs prints the line the
        // story had already finished ("item is 2.") and THEN reports the
        // fault; brink reports the fault alone. The output is discarded
        // inside the runtime — `drive_to_terminal`'s `?` drops the steps it
        // had accumulated — so no studio-side change can recover it, and
        // the repair is a change to the shape of an API `bevy-brink`, the
        // CLI and the wasm bindings share. If this starts failing because
        // the line arrives, the engine was fixed: assert the line instead.
        assert!(
            line_texts(&started).is_empty(),
            "a faulting turn still loses its output: {started:?}"
        );
        let Some(PlayError::Runtime(fault)) = &started.error else {
            panic!("the run faults: {started:?}");
        };
        let Some((path, line)) = &fault.at else {
            panic!("the fault names its site: {fault:?}");
        };
        assert_eq!(path, "main.ink");
        assert!(
            (3..=7).contains(line),
            "the site is the comparison inside `price`, not the call: {fault:?}"
        );
        assert!(
            fault.message.contains("Equal"),
            "the engine's own words are kept: {fault:?}"
        );
        // The site rides the rendered message too, the way ink's does.
        let rendered = started.error.as_ref().expect("just matched").to_string();
        assert!(
            rendered.contains(&format!("{path}:{line}")),
            "the message names the site: {rendered}"
        );

        // The corpse is readable. Dropping it unread is what used to leave
        // the State View saying nothing was running over a transcript that
        // had just died, with the values explaining the fault already gone.
        let after = play(&worker, PlayCommand::Snapshot);
        let state = after.state.expect("the faulted state is kept");
        assert_eq!(state.faulted.as_ref(), Some(fault), "{state:?}");
        assert!(
            state.globals.iter().any(|(name, _)| name == "Items"),
            "it is a real snapshot, not a stub: {state:?}"
        );

        // ...but only until something supersedes it. A Stop is the author
        // saying they are done with it.
        let _ = play(&worker, PlayCommand::Stop);
        let cleared = play(&worker, PlayCommand::Snapshot);
        assert_eq!(cleared.state, None, "{cleared:?}");
    }

    /// The native player advances a line at a time, never a whole turn
    /// (decision log 2026-10-09): Start and Next each deliver one line,
    /// and the last line before a choice comes with the choices.
    #[test]
    fn play_advances_a_line_at_a_time() {
        use crate::play::StopKind;
        let tree = nav_tree("play-lines");
        let worker = drive(&tree);
        let first = play(&worker, PlayCommand::Start { at: None });
        assert_eq!(line_texts(&first), ["Start here."], "{first:?}");
        assert_eq!(first.stop.as_ref().map(|s| s.kind), Some(StopKind::Line));
        let second = play(&worker, PlayCommand::Next);
        assert_eq!(line_texts(&second), ["Hello."], "{second:?}");
        assert_eq!(
            second.stop.as_ref().map(|s| s.kind),
            Some(StopKind::Choices),
            "{second:?}"
        );
    }

    #[test]
    fn play_runs_to_choices_and_on_through_one() {
        use crate::play::{PlayError, PlayStep};
        let tree = nav_tree("play");
        let worker = drive(&tree);

        // Nothing running yet.
        let early = play(&worker, PlayCommand::Choose(0));
        assert_eq!(early.error, Some(PlayError::NotStarted));

        // No brink.toml: `main.ink` stands in for the entry.
        let started = play_turn(&worker, PlayCommand::Start { at: None });
        assert_eq!(started.error, None, "{started:?}");
        assert_eq!(line_texts(&started), ["Start here.", "Hello."]);
        let Some(PlayStep::Choices(choices)) = started.steps.last() else {
            panic!("ends on the choices: {started:?}");
        };
        assert_eq!(choices.len(), 2);
        assert!(choices.iter().all(|c| c.sticky));
        assert!(
            choices[0]
                .source
                .as_ref()
                .is_some_and(|l| l.path == "greet.ink"),
            "the choice knows where it was written: {choices:?}"
        );

        let again = play_turn(&worker, PlayCommand::Choose(0));
        assert_eq!(again.error, None, "{again:?}");
        assert_eq!(line_texts(&again), ["Hello."]);
        assert!(matches!(again.steps.last(), Some(PlayStep::Choices(_))));

        let stop = play_turn(&worker, PlayCommand::Choose(1));
        assert_eq!(stop.error, None, "{stop:?}");
        assert_eq!(stop.steps.last(), Some(&PlayStep::Done));
        assert!(stop.is_over());

        // Play from here: straight into the knot, no "Start here.".
        let from = play_turn(
            &worker,
            PlayCommand::Start {
                at: Some("greet".to_owned()),
            },
        );
        assert_eq!(from.error, None, "{from:?}");
        assert_eq!(line_texts(&from), ["Hello."]);

        // An edit after a start is not folded in until the next start.
        worker.send(Request::Edit {
            path: "greet.ink".to_owned(),
            text: GREET.replace("Hello.", "Hi."),
            revision: 1,
        });
        let stale = play_turn(&worker, PlayCommand::Choose(0));
        assert_eq!(line_texts(&stale), ["Hello."]);
        let fresh = play_turn(&worker, PlayCommand::Start { at: None });
        assert_eq!(line_texts(&fresh), ["Start here.", "Hi."]);

        // A broken project has no program to run.
        worker.send(Request::Edit {
            path: "main.ink".to_owned(),
            text: "-> nowhere\n".to_owned(),
            revision: 2,
        });
        let broken = play(&worker, PlayCommand::Start { at: None });
        assert!(
            matches!(&broken.error, Some(PlayError::Compile(errors)) if !errors.is_empty()),
            "{broken:?}"
        );
    }

    fn offset_of(haystack: &str, needle: &str) -> u32 {
        u32::try_from(haystack.find(needle).expect("the fixture names it")).expect("fits")
    }

    #[test]
    fn definition_jumps_across_files_to_the_declaration() {
        let tree = nav_tree("def");
        let (mut session, _) = open_tree(&tree);
        let _ = analyze(&mut session, &ConfigState::default(), 1);
        let at = offset_of(MAIN, "greet\n") + 1;
        let QueryResult::Definition(Some(loc)) = answer(
            &mut session,
            &QueryKind::Definition {
                path: "main.ink".to_owned(),
                offset: at,
            },
        ) else {
            panic!("the divert must resolve");
        };
        assert_eq!(loc.path, "greet.ink");
        assert_eq!(
            &GREET[loc.start as usize..loc.end as usize],
            "greet",
            "the target is the declared name, not the whole header"
        );
    }

    #[test]
    fn definition_on_an_include_jumps_to_the_start_of_that_file() {
        // An include is a reference to a file the way a divert is a
        // reference to a knot; Cmd-clicking one lands in it.
        let tree = nav_tree("include");
        let (mut session, _) = open_tree(&tree);
        let _ = analyze(&mut session, &ConfigState::default(), 1);
        let QueryResult::Definition(Some(loc)) = answer(
            &mut session,
            &QueryKind::Definition {
                path: "main.ink".to_owned(),
                offset: offset_of(MAIN, "greet.ink") + 3,
            },
        ) else {
            panic!("an INCLUDE must resolve to its file");
        };
        assert_eq!((loc.path.as_str(), loc.start, loc.end), ("greet.ink", 0, 0));
    }

    #[test]
    fn definition_on_prose_is_an_ordinary_none_not_unavailable() {
        let tree = nav_tree("def-none");
        let (mut session, _) = open_tree(&tree);
        let _ = analyze(&mut session, &ConfigState::default(), 1);
        let result = answer(
            &mut session,
            &QueryKind::Definition {
                path: "main.ink".to_owned(),
                offset: offset_of(MAIN, "here"),
            },
        );
        assert!(
            matches!(result, QueryResult::Definition(None)),
            "got {result:?}"
        );
        let missing = answer(
            &mut session,
            &QueryKind::Definition {
                path: "nope.ink".to_owned(),
                offset: 0,
            },
        );
        assert!(
            matches!(missing, QueryResult::Unavailable),
            "a file the session does not hold is Unavailable, not None"
        );
    }

    #[test]
    fn references_are_classified_and_ordered_by_file_then_offset() {
        let tree = nav_tree("refs");
        let (mut session, _) = open_tree(&tree);
        let _ = analyze(&mut session, &ConfigState::default(), 1);
        // Asked from the declaration, with it included.
        let QueryResult::References(refs) = answer(
            &mut session,
            &QueryKind::References {
                path: "greet.ink".to_owned(),
                offset: offset_of(GREET, "greet") + 2,
                include_declaration: true,
            },
        ) else {
            panic!("references must answer");
        };
        let summary: Vec<(&str, ReferenceKind)> = refs
            .iter()
            .map(|r| (r.location.path.as_str(), r.kind))
            .collect();
        assert_eq!(
            summary,
            [
                ("greet.ink", ReferenceKind::Decl),
                ("greet.ink", ReferenceKind::Divert),
                ("main.ink", ReferenceKind::Divert),
            ],
            "decl first in its file, then the two diverts, files in order"
        );
        let mut sorted = refs.clone();
        sorted.sort_by(|a, b| {
            (&a.location.path, a.location.start).cmp(&(&b.location.path, b.location.start))
        });
        assert_eq!(refs, sorted);

        // Without the declaration, only the sites remain.
        let QueryResult::References(sites) = answer(
            &mut session,
            &QueryKind::References {
                path: "main.ink".to_owned(),
                offset: offset_of(MAIN, "greet\n") + 1,
                include_declaration: false,
            },
        ) else {
            panic!("references must answer");
        };
        assert!(sites.iter().all(|r| r.kind != ReferenceKind::Decl));
        assert_eq!(sites.len(), 2);
    }

    #[test]
    fn prepare_rename_offers_the_name_and_refuses_prose() {
        let tree = nav_tree("prep");
        let (mut session, _) = open_tree(&tree);
        let _ = analyze(&mut session, &ConfigState::default(), 1);
        let at = offset_of(MAIN, "greet\n") + 1;
        let QueryResult::PrepareRename(Some((start, end))) = answer(
            &mut session,
            &QueryKind::PrepareRename {
                path: "main.ink".to_owned(),
                offset: at,
            },
        ) else {
            panic!("a divert target is renameable");
        };
        assert_eq!(&MAIN[start as usize..end as usize], "greet");
        let prose = answer(
            &mut session,
            &QueryKind::PrepareRename {
                path: "main.ink".to_owned(),
                offset: offset_of(MAIN, "here"),
            },
        );
        assert!(
            matches!(prose, QueryResult::PrepareRename(None)),
            "got {prose:?}"
        );
    }

    /// Apply a plan's edits to in-memory sources, last-to-first per file.
    fn apply_plan(plan: &crate::query::RenamePlan, files: &mut BTreeMap<String, String>) {
        let mut edits = plan.edits.clone();
        edits.sort_by(|a, b| (&b.path, b.start).cmp(&(&a.path, a.start)));
        for e in edits {
            let text = files
                .get_mut(&e.path)
                .expect("an edited file is a known file");
            text.replace_range(e.start as usize..e.end as usize, &e.new_text);
        }
    }

    #[test]
    fn a_safe_rename_edits_every_site_across_files_and_stays_clean() {
        let tree = nav_tree("rename");
        let (mut session, _) = open_tree(&tree);
        let _ = analyze(&mut session, &ConfigState::default(), 1);
        let QueryResult::Rename(Some(plan)) = answer(
            &mut session,
            &QueryKind::Rename {
                path: "main.ink".to_owned(),
                offset: offset_of(MAIN, "greet\n") + 1,
                new_name: "hello".to_owned(),
            },
        ) else {
            panic!("the rename must be computable");
        };
        assert_eq!(plan.old_name, "greet");
        assert!(plan.is_safe(), "introduced {:?}", plan.introduced);
        assert!(!plan.external);
        assert_eq!(plan.files(), ["greet.ink", "main.ink"]);
        assert_eq!(plan.edits.len(), 3, "the declaration and both diverts");

        let mut files: BTreeMap<String, String> = BTreeMap::new();
        files.insert("main.ink".to_owned(), MAIN.to_owned());
        files.insert("greet.ink".to_owned(), GREET.to_owned());
        apply_plan(&plan, &mut files);
        assert!(files["greet.ink"].starts_with("=== hello ==="));
        assert!(files["main.ink"].contains("-> hello\n"));
        assert!(
            !files["greet.ink"].contains("greet"),
            "no site may be left behind"
        );

        // The renamed program must analyze clean — the promise a safe plan
        // makes, checked against a fresh session rather than the gate's own
        // word for it.
        for (path, text) in &files {
            session.update_source(path, text.clone());
        }
        let after = analyze(&mut session, &ConfigState::default(), 2);
        assert!(after.diagnostics.is_empty(), "got {:?}", after.diagnostics);
    }

    #[test]
    fn a_rename_that_would_collide_is_reported_not_refused() {
        // Two knots; renaming one onto the other's name is computable but
        // breaks the program. The plan comes back WITH its report, so the UI
        // can show what breaks and offer Force (ruled 2026-06-20).
        let tree = Tree::new(
            "collide",
            &[(
                "main.ink",
                "-> a\n=== a ===\nA.\n-> b\n=== b ===\nB.\n-> DONE\n",
            )],
        );
        let (mut session, _) = open_tree(&tree);
        let _ = analyze(&mut session, &ConfigState::default(), 1);
        let src = "-> a\n=== a ===\nA.\n-> b\n=== b ===\nB.\n-> DONE\n";
        let QueryResult::Rename(Some(plan)) = answer(
            &mut session,
            &QueryKind::Rename {
                path: "main.ink".to_owned(),
                offset: offset_of(src, "=== a") + 4,
                new_name: "b".to_owned(),
            },
        ) else {
            panic!("a colliding rename is still computable");
        };
        assert!(!plan.is_safe());
        assert!(
            !plan.introduced.is_empty(),
            "the report must say what breaks"
        );
        assert!(
            plan.introduced
                .iter()
                .all(|d| d.path == "main.ink" && d.line >= 1)
        );
    }

    #[test]
    fn folding_offers_structural_folds_only_sorted_and_non_empty() {
        let tree = nav_tree("fold");
        let (mut session, _) = open_tree(&tree);
        let _ = analyze(&mut session, &ConfigState::default(), 1);
        let QueryResult::FoldingRanges(folds) = answer(
            &mut session,
            &QueryKind::FoldingRanges {
                path: "greet.ink".to_owned(),
            },
        ) else {
            panic!("folding must answer");
        };
        assert!(!folds.is_empty(), "a knot with a body is foldable");
        assert!(
            folds.contains(&Fold {
                start_line: 0,
                end_line: 4
            }),
            "the knot folds from its header to its last line; got {folds:?}"
        );
        assert!(folds.iter().all(|f| f.end_line > f.start_line));
        let mut sorted = folds.clone();
        sorted.sort_by_key(|f| (f.start_line, f.end_line));
        assert_eq!(folds, sorted);
    }

    // ── Fixes (INVENTORY §0 item 3) ────────────────────────────────

    use crate::fixes::{FixScope, Tier};

    /// `greet` takes one parameter; the call over-supplies two — E031, whose
    /// fixer is Safe (`brink_ide::arity_trim_fix`).
    const FIXABLE: &str = "=== greet(name) ===\n~ return \"Hi \" + name\n\n=== main ===\n~ temp r = greet(\"Al\", \"Bob\")\n{r}\n-> DONE\n";
    const FIXED: &str = "=== greet(name) ===\n~ return \"Hi \" + name\n\n=== main ===\n~ temp r = greet(\"Bob\")\n{r}\n-> DONE\n";

    fn fixable_tree(name: &str) -> Tree {
        Tree::new(
            name,
            &[
                (
                    "brink.toml",
                    "[project]\nentry = \"test.ink\"\ndialect = \"brink\"\n",
                ),
                ("test.ink", FIXABLE),
            ],
        )
    }

    #[test]
    fn fixes_under_the_cursor_are_offered_with_their_tier_and_edits() {
        let tree = fixable_tree("fixes-at");
        let (mut session, _, config) = open_tree_with_config(&tree);
        let _ = analyze(&mut session, &config, 1);
        let QueryResult::FixesAt(fixes) = answer(
            &mut session,
            &QueryKind::FixesAt {
                path: "test.ink".to_owned(),
                offset: offset_of(FIXABLE, "greet(\"Al\"") + 2,
            },
        ) else {
            panic!("fixes must answer");
        };
        assert_eq!(fixes.len(), 1, "{fixes:?}");
        assert_eq!(fixes[0].code, "E031");
        assert_eq!(fixes[0].tier, Tier::Safe);
        assert!(fixes[0].caret.is_none());
        let mut text = FIXABLE.to_owned();
        for e in fixes[0].edits.iter().rev() {
            assert_eq!(e.path, "test.ink");
            text.replace_range(e.start as usize..e.end as usize, &e.new_text);
        }
        assert_eq!(text, FIXED);
    }

    #[test]
    fn completions_are_narrowed_to_what_was_typed_and_ranked() {
        // The kit's menu shows items in the order given and narrows nothing:
        // best match first, then this file, then the files it includes,
        // then the rest; a name without the typed letters in order is gone.
        let main = "INCLUDE b.ink\n-> f1_k\n=== f1_kz ===\n-> DONE\n";
        let tree = Tree::new(
            "ranked_completions",
            &[
                ("main.ink", main),
                ("b.ink", "=== f1_k2 ===\n-> DONE\n"),
                (
                    "c.ink",
                    "=== f1_k10 ===\n-> DONE\n=== f79_k3 ===\n-> DONE\n=== xf1_k ===\n-> DONE\n",
                ),
            ],
        );
        let (mut session, _, config) = open_tree_with_config(&tree);
        let _ = analyze(&mut session, &config, 1);
        let offset = main.find("f1_k\n").expect("typed") + 4;
        let QueryResult::Completions(items) = answer(
            &mut session,
            &QueryKind::Completions {
                path: "main.ink".to_owned(),
                offset: u32::try_from(offset).expect("small"),
            },
        ) else {
            panic!("completions must answer");
        };
        let labels: Vec<&str> = items.iter().map(|c| c.label.as_str()).collect();
        assert_eq!(labels, ["f1_kz", "f1_k2", "f1_k10", "xf1_k"]);

        // c.ink is not reached from main.ink: its rows say where they are
        // from, and carry the INCLUDE that accepting one adds, after the
        // INCLUDE block. b.ink's, reached already, carry nothing.
        let include_at = u32::try_from("INCLUDE b.ink\n".len()).expect("small");
        let far = &items[2];
        assert_eq!(far.detail.as_deref(), Some("from c.ink"));
        assert_eq!(
            far.extra_edits,
            [("INCLUDE c.ink\n".to_owned(), include_at..include_at)]
        );
        let near = &items[1];
        assert_eq!(near.detail, None);
        assert!(near.extra_edits.is_empty());
    }

    /// Issues #3852 and #3857.
    #[test]
    fn a_brink_function_completes_its_locals_and_the_built_ins() {
        let main = "fn q(lead: int): int {\n  let less = 1;\n  return le;\n}\n";
        let tree = Tree::new("native_completions", &[("main.brink", main)]);
        let (mut session, _, config) = open_tree_with_config(&tree);
        let _ = analyze(&mut session, &config, 1);
        let offset = main.find("le;").expect("typed") + 2;
        let QueryResult::Completions(items) = answer(
            &mut session,
            &QueryKind::Completions {
                path: "main.brink".to_owned(),
                offset: u32::try_from(offset).expect("small"),
            },
        ) else {
            panic!("completions must answer");
        };
        let labels: Vec<&str> = items.iter().map(|c| c.label.as_str()).collect();
        assert_eq!(labels[..3], ["lead", "less", "len"], "{labels:?}");
    }

    /// An ink file can't include a `.brink` file (#3864).
    #[test]
    fn an_ink_file_completes_nothing_from_a_brink_file() {
        let main = "-> sho\n";
        let tree = Tree::new(
            "ink_beside_brink",
            &[
                ("main.ink", main),
                ("shore.ink", "=== shore ===\nSand.\n-> END\n"),
                ("shop.brink", "pub flow shop() {\n  Shop.\n  -> END\n}\n"),
            ],
        );
        let (mut session, _, config) = open_tree_with_config(&tree);
        let _ = analyze(&mut session, &config, 1);
        let QueryResult::Completions(items) = answer(
            &mut session,
            &QueryKind::Completions {
                path: "main.ink".to_owned(),
                offset: u32::try_from(main.len() - 1).expect("small"),
            },
        ) else {
            panic!("completions must answer");
        };
        let labels: Vec<&str> = items.iter().map(|c| c.label.as_str()).collect();
        assert!(labels.contains(&"shore"), "{labels:?}");
        assert!(!labels.contains(&"shop"), "{labels:?}");
    }

    #[test]
    fn an_include_path_completes_the_files_not_yet_included() {
        // #3731: from the main file's folder, not itself, not one it
        // includes already, not std/, narrowed to what was typed, and each
        // replacing the whole path.
        let tree = Tree::new(
            "include_complete",
            &[
                ("main.ink", "INCLUDE parts/a.ink\nINCLUDE pa\n-> DONE\n"),
                ("parts/a.ink", "A.\n"),
                ("parts/b.ink", "B.\n"),
                ("other.ink", "O.\n"),
            ],
        );
        let (mut session, _, config) = open_tree_with_config(&tree);
        let _ = analyze(&mut session, &config, 1);
        let source = "INCLUDE parts/a.ink\nINCLUDE pa\n-> DONE\n";
        let offset = source.find("pa\n").expect("typed") + 2;
        let QueryResult::Completions(items) = answer(
            &mut session,
            &QueryKind::Completions {
                path: "main.ink".to_owned(),
                offset: u32::try_from(offset).expect("small"),
            },
        ) else {
            panic!("completions must answer");
        };
        let start = u32::try_from(offset - 2).expect("small");
        let end = u32::try_from(offset).expect("small");
        let got: Vec<_> = items
            .iter()
            .map(|c| (c.label.as_str(), c.kind, c.replace.clone()))
            .collect();
        assert_eq!(
            got,
            [(
                "parts/b.ink",
                crate::query::CompletionKind::File,
                Some(("parts/b.ink".to_owned(), start..end))
            )],
            "narrowed to what was typed: `other.ink` has no `pa` in it"
        );
    }

    #[test]
    fn offers_pair_each_fix_with_its_diagnostic_and_count_the_batch() {
        let tree = fixable_tree("offers");
        let (mut session, _, config) = open_tree_with_config(&tree);
        let analyzed = analyze(&mut session, &config, 1);
        let QueryResult::FixOffers(offers) = answer(&mut session, &QueryKind::FixOffers) else {
            panic!("offers must answer");
        };
        assert_eq!(offers.offers.len(), 1, "{:?}", offers.offers);
        let offer = &offers.offers[0];
        assert!(offer.batchable, "a Safe fix is batchable by default");
        // The pairing key is exactly the diagnostic the Problems row shows.
        let shown = analyzed
            .diagnostics
            .get("test.ink")
            .expect("the row exists")
            .iter()
            .any(|d| d.start == offer.start && d.end == offer.end && d.code == offer.code);
        assert!(shown, "an offer must name a visible row: {offer:?}");
        assert_eq!(offers.batchable, 1, "Fix all safe (1)");
    }

    /// `[lints]` sets how a problem is reported. A code that it allows has no
    /// row, and so no fix that "fix all" counts or applies (#3494).
    #[test]
    fn the_projects_lints_apply_to_the_problems_and_their_fixes() {
        let tree = Tree::new("lints", &[("main.ink", "Hi.\n~\n-> END\n")]);
        for (level, severities, fixes) in [
            ("allow", vec![], 0),
            ("warn", vec![Severity::Warning], 1),
            ("deny", vec![Severity::Error], 1),
        ] {
            let config = format!("[lints]\nE014 = \"{level}\"\n");
            std::fs::write(tree.0.join("brink.toml"), config).expect("written");
            let (mut session, _, config) = open_tree_with_config(&tree);
            let analyzed = analyze(&mut session, &config, 1);
            let rows = analyzed.diagnostics.get("main.ink");
            let shown: Vec<_> = rows.into_iter().flatten().map(|d| d.severity).collect();
            assert_eq!(shown, severities, "{level}");
            assert_eq!(crate::fixes::offers(&session).batchable, fixes, "{level}");
            let report = crate::fixes::fix_all(&mut session, &FixScope::Project);
            assert_eq!(report.map(|r| r.applied), Some(fixes), "{level}");
        }
    }

    #[test]
    fn fix_all_answers_the_fixed_text_and_leaves_the_session_as_found() {
        let tree = fixable_tree("fix-all");
        let (mut session, _, config) = open_tree_with_config(&tree);
        let _ = analyze(&mut session, &config, 1);
        let QueryResult::FixAll(report) = answer(
            &mut session,
            &QueryKind::FixAll {
                scope: FixScope::Project,
            },
        ) else {
            panic!("fix all must answer");
        };
        assert_eq!(report.applied, 1);
        assert_eq!(report.remaining, 0);
        assert!(!report.cap_hit);
        assert_eq!(
            report.files,
            vec![("test.ink".to_owned(), FIXED.to_owned())]
        );
        // Rolled back: the host owns the write, and its undo must not
        // snapshot the fixed text.
        let id = session.file_id("test.ink").expect("held");
        assert_eq!(session.source(id), Some(FIXABLE));
        // A file scope naming an unknown file is Unavailable, not a panic.
        assert!(matches!(
            answer(
                &mut session,
                &QueryKind::FixAll {
                    scope: FixScope::File("nope.ink".to_owned()),
                },
            ),
            QueryResult::Unavailable
        ));
    }

    #[test]
    fn refactors_resolve_to_new_text_for_both_languages() {
        let tree = Tree::new(
            "refactor",
            &[
                (
                    "main.ink",
                    "=== zeta ===\nZ.\n-> DONE\n=== alpha ===\nA.\n-> DONE\n",
                ),
                (
                    "mod.brink",
                    "flow zeta() {\n  Z.\n}\n\nflow alpha() {\n  A.\n}\n",
                ),
            ],
        );
        let (mut session, _) = open_tree(&tree);
        let _ = analyze(&mut session, &ConfigState::default(), 1);
        for (path, offset) in [("main.ink", 4), ("mod.brink", 5)] {
            let QueryResult::Refactors(found) = answer(
                &mut session,
                &QueryKind::Refactors {
                    path: path.to_owned(),
                    offset,
                },
            ) else {
                panic!("refactors must answer");
            };
            let sort = found
                .iter()
                .find(|r| r.title.to_lowercase().contains("sort"))
                .expect("two unsorted knots offer a sort");
            let QueryResult::ResolvedRefactor(Some(text)) = answer(
                &mut session,
                &QueryKind::ResolveRefactor {
                    path: path.to_owned(),
                    data: sort.data.clone(),
                },
            ) else {
                panic!("the sort must resolve");
            };
            assert!(text.find("alpha").expect("alpha") < text.find("zeta").expect("zeta"));
        }
    }

    #[test]
    fn format_answers_the_formatter_output_for_both_languages() {
        let messy = "=== start ===\n  Hello.\n* [Go]\n        Went.\n-> DONE\n";
        let tree = Tree::new(
            "format",
            &[
                ("main.ink", messy),
                ("mod.brink", "flow main {\n     Hello.\n}\n"),
            ],
        );
        let (mut session, _) = open_tree(&tree);
        let _ = analyze(&mut session, &ConfigState::default(), 1);
        let QueryResult::Formatted(Some(text)) = answer(
            &mut session,
            &QueryKind::Format {
                path: "main.ink".to_owned(),
            },
        ) else {
            panic!("messy ink must format");
        };
        assert_ne!(text, messy);
        // The same answer `brink fmt` gives, with the project's indent.
        assert_eq!(
            text,
            brink_ide::format("main.ink", messy, None).expect("ink always formats")
        );
        // Formatting is idempotent, and an unchanged file answers None.
        session.update_source("main.ink", text.clone());
        assert!(matches!(
            answer(
                &mut session,
                &QueryKind::Format {
                    path: "main.ink".to_owned()
                }
            ),
            QueryResult::Formatted(None)
        ));
        let QueryResult::Formatted(Some(text)) = answer(
            &mut session,
            &QueryKind::Format {
                path: "mod.brink".to_owned(),
            },
        ) else {
            panic!("messy brink must format");
        };
        assert_eq!(text, "flow main {\n    Hello.\n}\n");
    }

    #[test]
    fn opening_a_tree_with_no_sources_is_an_error_not_a_panic() {
        let tree = Tree::new("empty", &[("README.md", "nothing here\n")]);
        let mut session = session_with_stdlib();
        let err =
            open(&mut session, tree.0.clone(), None).expect_err("no sources must be an error");
        assert!(err.contains("no .brink or .ink files"), "got {err}");
    }

    #[test]
    fn the_story_graph_query_answers_with_nodes_and_edges() {
        let tree = Tree::new(
            "graph",
            &[
                ("brink.toml", "[project]\nentry = \"main.ink\"\n"),
                (
                    "main.ink",
                    "-> shore\n=== shore ===\nThe tide.\n* [Walk] -> light\n=== light ===\nThe lamp.\n-> END\n",
                ),
            ],
        );
        let worker = drive(&tree);
        let (reply, answer) = async_channel::bounded(1);
        worker.send(Request::Query {
            kind: QueryKind::StoryGraph,
            reply,
        });
        let QueryResult::StoryGraph(graph) = answer.recv_blocking().expect("answered") else {
            panic!("a story graph");
        };
        let names: Vec<&str> = graph.nodes.iter().map(|n| n.id.as_str()).collect();
        assert!(names.contains(&"shore"), "{names:?}");
        assert!(names.contains(&"light"), "{names:?}");
        assert_eq!(
            graph.entry.as_deref(),
            Some("shore"),
            "the entry is the root"
        );
        // The choice's target is an edge, and it knows where it was
        // written — which is how following one opens the source.
        let choice = graph
            .edges
            .iter()
            .find(|e| e.from == "shore" && e.to == "light")
            .expect("shore -> light");
        assert_eq!(choice.kind, "choice");
        let (path, start, end) = choice.site.clone().expect("a site");
        assert_eq!(path, "main.ink");
        assert!(end > start);
        // `-> END` is a pseudo-node: it is nowhere in the text.
        let end_node = graph.nodes.iter().find(|n| n.kind == "end");
        assert!(end_node.is_some_and(|n| n.file.is_none() && n.range.is_none()));
    }

    #[test]
    fn a_config_that_points_at_a_file_reports_it_as_an_artifact() {
        // `[dialogue] file = "dialect.json"` is what Settings ▸
        // Conventions writes when a dialect will not fit the table. Until
        // the artifact rode `Opened`, nothing in the studio could open the
        // file it had just written.
        let tree = Tree::new(
            "artifact",
            &[
                (
                    "brink.toml",
                    "[project]\nentry = \"start.ink\"\n\n[dialogue]\nfile = \"dialect.json\"\n",
                ),
                ("start.ink", "Hello.\n-> DONE\n"),
                ("dialect.json", "{\n  \"elements\": []\n}\n"),
            ],
        );
        let (_session, opened, _state) = open_tree_with_config(&tree);
        assert_eq!(
            opened.artifacts,
            vec![(
                "dialect.json".to_owned(),
                "{\n  \"elements\": []\n}\n".to_owned()
            )],
            "the config's own reader says which files it read"
        );
        assert!(
            !opened.files.iter().any(|f| f == "dialect.json"),
            "an artifact is not a source"
        );
    }

    /// An undeclared `<shake>`: silent while markup is freeform, `E164`
    /// once a host manifest declares a vocabulary without it.
    const SHAKE: &str = "flow a() {\n  <shake power=\"9\">whoa</shake>\n}\n";
    const HOST_TOML: &str = "[project]\ndialect = \"brink\"\nentry = \"story.brink\"\n\n[host]\nmanifest = \"build/host.json\"\n";
    const MARKUP_B: &str = r#"{ "markup": [{ "name": "b" }] }"#;

    fn codes_in(analyzed: &Analyzed, path: &str) -> Vec<String> {
        analyzed
            .diagnostics
            .get(path)
            .map(|diags| diags.iter().map(|d| d.code.clone()).collect())
            .unwrap_or_default()
    }

    #[test]
    fn the_manifest_brink_toml_names_reaches_analysis() {
        let tree = Tree::new(
            "host-manifest",
            &[
                ("brink.toml", HOST_TOML),
                ("story.brink", SHAKE),
                ("build/host.json", MARKUP_B),
            ],
        );
        let (mut session, opened, state) = open_tree_with_config(&tree);
        assert!(
            opened.config_reads.iter().any(|r| r == "build/host.json"),
            "the watcher follows it: {:?}",
            opened.config_reads
        );
        assert!(
            opened.artifacts.iter().any(|(p, _)| p == "build/host.json"),
            "and the mirror holds it like any file the config points at"
        );
        let analyzed = analyze(&mut session, &state, 1);
        assert!(
            codes_in(&analyzed, "story.brink").contains(&"E164".to_owned()),
            "{:?}",
            analyzed.diagnostics
        );
    }

    #[test]
    fn a_manifest_that_appears_later_applies_and_one_that_goes_warns() {
        let tree = Tree::new(
            "host-manifest-later",
            &[("brink.toml", HOST_TOML), ("story.brink", SHAKE)],
        );
        let (mut session, opened, mut state) = open_tree_with_config(&tree);
        assert!(
            opened.config_reads.iter().any(|r| r == "build/host.json"),
            "followed although it is not there yet: {:?}",
            opened.config_reads
        );
        let analyzed = analyze(&mut session, &state, 1);
        assert!(
            analyzed
                .config_warnings
                .iter()
                .any(|w| w.contains("build/host.json")),
            "a warning on brink.toml, not a failure: {:?}",
            analyzed.config_warnings
        );
        assert!(!codes_in(&analyzed, "story.brink").contains(&"E164".to_owned()));

        // The host writes it: the project hands the worker the text, as an
        // edit to a file the config reads.
        state
            .artifacts
            .insert("build/host.json".to_owned(), MARKUP_B.to_owned());
        let text = state.text.clone();
        apply_config_text(&mut session, &mut state, &text);
        let analyzed = analyze(&mut session, &state, 2);
        assert!(
            analyzed.config_warnings.is_empty(),
            "{:?}",
            analyzed.config_warnings
        );
        assert!(codes_in(&analyzed, "story.brink").contains(&"E164".to_owned()));

        // And it goes again (`Request::ArtifactRemoved`): the warning is
        // back and the manifest's checks with it are gone.
        state.artifacts.remove("build/host.json");
        let text = state.text.clone();
        apply_config_text(&mut session, &mut state, &text);
        let analyzed = analyze(&mut session, &state, 3);
        assert!(!analyzed.config_warnings.is_empty());
        assert!(!codes_in(&analyzed, "story.brink").contains(&"E164".to_owned()));
    }

    #[test]
    fn analysis_ships_each_files_prose_and_not_its_machinery() {
        // The Read view keeps exactly these at full strength, so the
        // markup must fall OUTSIDE them: the knot header, the divert, the
        // choice bullet and the interpolation inside a line of prose.
        let source = "=== start ===\nYou have {gold} coins.\n* [Run] Away you go.\n-> DONE\n";
        let tree = Tree::new(
            "prose",
            &[
                ("brink.toml", "[project]\nentry = \"start.ink\"\n"),
                ("start.ink", source),
            ],
        );
        let (mut session, _opened, state) = open_tree_with_config(&tree);
        let analyzed = analyze(&mut session, &state, 1);
        let ranges = analyzed.prose.get("start.ink").expect("the file has prose");
        let prose: Vec<&str> = ranges
            .iter()
            .map(|&(a, b)| &source[a as usize..b as usize])
            .collect();
        let joined = prose.concat();
        for word in ["You have", "coins.", "Run", "Away you go."] {
            assert!(joined.contains(word), "{word:?} is prose: {prose:?}");
        }
        for machinery in ["===", "{gold}", "gold", "->", "DONE", "*"] {
            assert!(
                !prose.iter().any(|p| p.contains(machinery)),
                "{machinery:?} is not prose: {prose:?}"
            );
        }
        assert!(
            !analyzed.prose.contains_key("brink.toml"),
            "the config has no prose"
        );
    }

    #[test]
    fn the_outline_says_what_each_declaration_is_and_a_globals_value() {
        let source = "VAR gold = 5 // coins\nCONST NAME = \"Ada\"\nLIST mood = happy, (sad)\n=== start ===\n= first\nHi.\n-> DONE\n=== function twice(x) ===\n~ return x * 2\n";
        let tree = Tree::new(
            "outline",
            &[
                ("brink.toml", "[project]\nentry = \"start.ink\"\n"),
                ("start.ink", source),
            ],
        );
        let (mut session, _opened, _state) = open_tree_with_config(&tree);
        let QueryResult::DocumentSymbols(symbols) = crate::query::answer(
            &mut session,
            &QueryKind::DocumentSymbols {
                path: "start.ink".to_owned(),
            },
        ) else {
            unreachable!("asked for document symbols")
        };
        let row = |name: &str| {
            symbols
                .iter()
                .find(|s| s.name == name)
                .map(|s| (s.kind, s.is_function, s.value.clone()))
        };
        use brink_ir::SymbolKind as K;
        assert_eq!(
            row("gold"),
            Some((K::Variable, false, Some("5".to_owned())))
        );
        assert_eq!(
            row("NAME"),
            Some((K::Constant, false, Some("\"Ada\"".to_owned())))
        );
        assert_eq!(
            row("mood"),
            Some((K::List, false, Some("happy, (sad)".to_owned())))
        );
        assert_eq!(row("start"), Some((K::Knot, false, None)));
        assert_eq!(row("twice"), Some((K::Knot, true, None)));
        let start = symbols.iter().find(|s| s.name == "start").expect("a knot");
        assert_eq!(start.children[0].kind, K::Stitch);
    }

    #[test]
    fn a_convention_claimed_line_reads_as_prose() {
        // `VENDOR` is claimed by the `cue` handler: it lowers to a call
        // over exactly its own text, which the checker's cut removes. The
        // Read view keeps it — a character's name is read.
        let story = "flow main() {\n  VENDOR\n  You shouldn't be here after dark.\n  -> END\n}\n";
        let tree = Tree::new(
            "claimed",
            &[
                (
                    "brink.toml",
                    "[project]\nentry = \"story.brink\"\nconventions = \"conventions.brink\"\n",
                ),
                (
                    "conventions.brink",
                    "@[convention(claims = \"^(?<name>[A-Z][A-Z '-]*)$\", order = 10)]\nfn cue(name: string) {\n  return \"-- \" + name + \" enters --\";\n}\n",
                ),
                ("story.brink", story),
            ],
        );
        let (mut session, _opened, state) = open_tree_with_config(&tree);
        let analyzed = analyze(&mut session, &state, 1);
        let prose: Vec<&str> = analyzed.prose["story.brink"]
            .iter()
            .map(|&(a, b)| &story[a as usize..b as usize])
            .collect();
        assert!(prose.contains(&"VENDOR"), "the cue is read: {prose:?}");
        assert!(
            prose.contains(&"You shouldn't be here after dark."),
            "{prose:?}"
        );
        assert!(!prose.iter().any(|p| p.contains("main")), "{prose:?}");
    }

    #[test]
    fn a_dialogue_dialect_classifies_the_cue_lines_analysis_ships() {
        // The `at-cue` preset is what `[dialogue] preset = "at-cue"`
        // resolves to: `@Name:` opens a run, `(aside)` is a parenthetical,
        // and the lines under a cue chain as dialogue. Without a dialect
        // the same source ships nothing, which is the other half of the
        // guard in `analyze`.
        let source = "@Alice:<>\nWhere have you been?\n(quietly)<>\nI waited.\n-> DONE\n";
        let plain = Tree::new(
            "no-dialect",
            &[
                ("brink.toml", "[project]\nentry = \"start.ink\"\n"),
                ("start.ink", source),
            ],
        );
        let (mut session, _opened, state) = open_tree_with_config(&plain);
        assert!(
            analyze(&mut session, &state, 1).cues.is_empty(),
            "no dialect, no cue lines"
        );

        let tree = Tree::new(
            "dialect",
            &[
                (
                    "brink.toml",
                    "[project]\nentry = \"start.ink\"\n\n[dialogue]\npreset = \"at-cue\"\n",
                ),
                ("start.ink", source),
            ],
        );
        let (mut session, _opened, state) = open_tree_with_config(&tree);
        let cues = analyze(&mut session, &state, 1).cues;
        let lines = cues.get("start.ink").expect("the file has cue lines");
        let kinds: Vec<&str> = lines.iter().map(|l| l.kind.as_str()).collect();
        assert!(
            kinds.contains(&"character") && kinds.contains(&"parenthetical"),
            "{kinds:?}"
        );
        // Every span is a real slice of the source, and the cue's sigils
        // sit inside its own line.
        for line in lines {
            let text = &source[line.start as usize..line.end as usize];
            assert!(!text.contains('\n'), "a cue line is one line: {text:?}");
            for (s, e) in &line.hidden {
                assert!(*s >= line.start && *e <= line.end, "{line:?}");
            }
        }
        let cue = lines
            .iter()
            .find(|l| l.kind == "character")
            .expect("a character cue");
        assert_eq!(&source[cue.start as usize..cue.end as usize], "@Alice:<>");
        assert!(
            !cue.hidden.is_empty(),
            "the `@` and `:` are hidden geometry"
        );
    }

    #[test]
    fn a_config_with_no_artifacts_reports_none() {
        let tree = Tree::new(
            "no-artifact",
            &[
                ("brink.toml", "[project]\nentry = \"start.ink\"\n"),
                ("start.ink", "Hello.\n-> DONE\n"),
            ],
        );
        let (_session, opened, _state) = open_tree_with_config(&tree);
        assert!(opened.artifacts.is_empty());
    }

    #[test]
    fn editing_brink_toml_reapplies_the_whole_file() {
        let tree = Tree::new(
            "reapply",
            &[
                (
                    "brink.toml",
                    "[project]\nentry = \"start.ink\"\ndrafts = [\"notes/**\"]\n",
                ),
                ("start.ink", "Hello.\n-> DONE\n"),
                ("other.ink", "Other.\n-> DONE\n"),
                (
                    "notes/scratch.ink",
                    "=== scratch ===\nUnreached.\n-> DONE\n",
                ),
            ],
        );
        let (mut session, opened, mut state) = open_tree_with_config(&tree);
        assert_eq!(
            opened.config.as_ref().map(|c| c.path.as_str()),
            Some("brink.toml")
        );
        assert!(
            !opened.files.iter().any(|f| f == "brink.toml"),
            "the config is not a source"
        );
        assert_eq!(state.entry(), Some("start.ink"));
        assert!(
            session
                .compilation_closure_paths()
                .contains(&"start.ink".to_owned())
        );

        // Repoint the entry and drop `drafts`: the closure moves, and the
        // draft mark goes — "unset means untouched" would have kept it.
        apply_config_text(
            &mut session,
            &mut state,
            "[project]\nentry = \"other.ink\"\n",
        );
        assert_eq!(state.entry(), Some("other.ink"));
        let closure = session.compilation_closure_paths();
        assert!(closure.contains(&"other.ink".to_owned()), "{closure:?}");
        assert!(!closure.contains(&"start.ink".to_owned()), "{closure:?}");
        assert!(
            session.draft_globs().is_empty(),
            "a key deleted from the file stops applying"
        );
        assert!(session.draft_paths().is_empty());
        let analyzed = analyze(&mut session, &state, 3);
        assert_eq!(analyzed.entry.as_deref(), Some("other.ink"));
        assert!(
            !analyzed.diagnostics.contains_key("brink.toml"),
            "{:?}",
            analyzed.diagnostics
        );
    }

    #[test]
    fn a_malformed_brink_toml_keeps_the_last_config_and_reports_it() {
        let tree = Tree::new(
            "malformed",
            &[
                ("brink.toml", "[project]\nentry = \"start.ink\"\n"),
                ("start.ink", "Hello.\n-> DONE\n"),
            ],
        );
        let (mut session, _, mut state) = open_tree_with_config(&tree);
        apply_config_text(&mut session, &mut state, "[project]\nentry = \"start.ink\n");
        assert!(state.error().is_some());
        assert_eq!(
            state.entry(),
            Some("start.ink"),
            "the last good config stays applied while the text is broken"
        );
        assert!(
            session
                .compilation_closure_paths()
                .contains(&"start.ink".to_owned())
        );
        let analyzed = analyze(&mut session, &state, 4);
        let rows = analyzed
            .diagnostics
            .get("brink.toml")
            .expect("the parse error is a Problems row on the config's path");
        assert_eq!(rows.len(), 1, "{rows:?}");
        assert_eq!(rows[0].severity, Severity::Error);
        assert_eq!(rows[0].code, CONFIG_CODE);

        // And it clears with the next parse that succeeds.
        apply_config_text(
            &mut session,
            &mut state,
            "[project]\nentry = \"start.ink\"\n",
        );
        assert!(state.error().is_none());
        assert!(
            !analyze(&mut session, &state, 5)
                .diagnostics
                .contains_key("brink.toml")
        );
    }

    #[test]
    fn the_draft_report_rides_the_analysis() {
        let tree = Tree::new(
            "report",
            &[
                (
                    "brink.toml",
                    "[project]\nentry = \"start.ink\"\ndrafts = [\"notes/**\", \"start.ink\", \"nothing/**\"]\n",
                ),
                ("start.ink", "Hello.\n-> DONE\n"),
                (
                    "notes/scratch.ink",
                    "=== scratch ===\nUnreached.\n-> DONE\n",
                ),
            ],
        );
        let (mut session, _, state) = open_tree_with_config(&tree);
        let analyzed = analyze(&mut session, &state, 1);
        assert!(analyzed.drafts_known);
        assert_eq!(
            analyzed.draft_globs,
            vec![
                DraftGlob {
                    glob: "notes/**".to_owned(),
                    drafts: vec!["notes/scratch.ink".to_owned()],
                    in_story: vec![],
                },
                DraftGlob {
                    glob: "start.ink".to_owned(),
                    drafts: vec![],
                    in_story: vec!["start.ink".to_owned()],
                },
                DraftGlob {
                    glob: "nothing/**".to_owned(),
                    drafts: vec![],
                    in_story: vec![],
                },
            ],
            "three states, in the author's order: drafts, reached, nothing"
        );
    }
}
