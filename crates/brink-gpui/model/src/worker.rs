//! The analysis worker — `docs/gpui-studio-spec.md` §3.3.
//!
//! The open project ([`LiveProject`]) lives here, on a thread of its own, and
//! the UI never touches it. It **moves** here rather than being shared, so no
//! question on another thread can hold up a keystroke.
//!
//! Everything crossing back is **plain data** — offsets, strings, enums.
//! No db handle, no salsa reference, nothing borrowing the project.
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

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::Instant;

use brink_db::{Change, Found, Language, LiveProject};
use brink_environment::{SettingsError, is_outside_folder};
use brink_project_config::{CONFIG_FILE_NAME, ConfigError, ProjectConfig};
use brink_source_tree::{OutsideAnswers, OutsideFile};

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
        /// Which folders outside `root` the author lets a story read.
        outside: OutsideAnswers,
    },
    /// The author answered whether a story may read a folder outside the
    /// project's, for this project or another one.
    SetOutsideAnswers(OutsideAnswers),
    /// An included file outside the project's folder changed on disk.
    OutsideFileChanged { path: String },
    /// Ask a question of the current analysis. Answered **after** every
    /// edit queued ahead of it, so it never sees stale text.
    Query {
        kind: QueryKind,
        /// A one-shot reply channel, so no request-id bookkeeping is needed
        /// on either side.
        reply: async_channel::Sender<QueryResult>,
    },
    /// The full text of one file, as the editor now holds it: a source, the
    /// project's `brink.toml` (`Opened::config`), or a file that names.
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
    /// project already has.
    AddFile { path: String, text: String },
    /// Adopt `path` as the project's `brink.toml` — a project that had
    /// none until the studio wrote one. The project's folder is the one it is
    /// in.
    SetConfig { path: String, text: String },
    /// A file left the project: forget it. A rename is a `RemoveFile`
    /// then an `AddFile`, in that order.
    RemoveFile { path: String },
    /// A file the config reads (an artifact) is gone from disk. Not a
    /// `RemoveFile`, which is about sources.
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
    /// What the story includes from outside the project's folder.
    pub outside: OutsideFiles,
    pub elapsed_ms: f64,
}

/// The files outside the project's folder that its story includes.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OutsideFiles {
    /// The ones in a folder that the author allowed, by their path from the
    /// project's folder. One that doesn't exist has no text.
    pub allowed: BTreeMap<String, Option<String>>,
    /// The folders that the author has to be asked about.
    pub asked: BTreeSet<String>,
}

/// The open project, and where it is on disk.
///
/// Everything `brink.toml` says is the [`LiveProject`]'s business, its rules for
/// one that is being typed included: while the text can't be read as a config,
/// the last one that could stays in use, and the error is a Problems row on the
/// config's own path.
pub(crate) struct OpenProject {
    pub(crate) live: LiveProject,
    root: PathBuf,
    outside: OutsideAnswers,
}

impl OpenProject {
    fn new(root: PathBuf, entry: Option<String>, outside: OutsideAnswers) -> Self {
        let mut live = crate::story::new_project();
        live.apply([Change::MainFile(entry)]);
        Self {
            live,
            root,
            outside,
        }
    }

    /// Take in what happened, and read the files the project has a use for now.
    pub(crate) fn apply(&mut self, changes: impl IntoIterator<Item = Change>) {
        self.live.apply(changes);
        let (root, outside) = (&self.root, &self.outside);
        self.live.load(|path| read(root, outside, path));
    }

    /// Take in the author's answers, and read or forget the files they are about.
    fn set_outside_answers(&mut self, answers: OutsideAnswers) {
        self.outside = answers;
        for path in self.outside_includes() {
            self.reread(&path);
        }
    }

    fn reread(&mut self, path: &str) {
        let found = read(&self.root, &self.outside, path);
        self.apply([Change::OnDisk {
            path: path.to_owned(),
            found,
        }]);
    }

    /// The files outside the project's folder that the story includes, whether
    /// they can be read or not.
    fn outside_includes(&self) -> Vec<String> {
        let files = self.live.referenced_files();
        let files = files.filter(|path| is_outside_include(path));
        files.map(str::to_owned).collect()
    }

    fn outside_files(&self) -> OutsideFiles {
        let root = self.root.to_string_lossy();
        let mut files = OutsideFiles::default();
        for path in self.outside_includes() {
            // First, because `find` would read the file again.
            if self.outside.allow(&root, &path) {
                let text = self.live.text(&path).map(str::to_owned);
                files.allowed.insert(path, text);
            } else if let OutsideFile::Ask { folder } = self.outside.find(&root, &path) {
                files.asked.insert(folder);
            }
        }
        files
    }

    pub(crate) fn set_text(&mut self, path: &str, text: String) {
        self.apply([Change::OnDisk {
            path: path.to_owned(),
            found: Found::Text(text),
        }]);
    }

    fn remove(&mut self, path: &str) {
        self.apply([Change::OnDisk {
            path: path.to_owned(),
            found: Found::Missing,
        }]);
    }

    fn config(&self) -> Option<&ProjectConfig> {
        self.live.settings().config.as_ref()
    }

    /// The path and the text of the project's `brink.toml`, if it has one.
    fn config_file(&self) -> Option<ConfigFile> {
        let path = self.live.config_path();
        let text = self.live.text(&path)?.to_owned();
        Some(ConfigFile { path, text })
    }

    /// Whether the prose is checked. It is unless `[prose] enable` says not to.
    fn checks_prose(&self) -> bool {
        let enable = self.config().and_then(|config| config.prose_enable);
        enable.unwrap_or(true)
    }

    /// The `[prose]` dialect as written, or `None` for the default.
    fn prose_dialect(&self) -> Option<String> {
        let dialect = self.config()?.prose_dialect?;
        Some(dialect.as_str().to_owned())
    }

    /// The words that are right in this project.
    fn dictionary(&self) -> Vec<String> {
        let words = self.config().map(|config| &config.prose_dictionary[..]);
        crate::prose::project_dictionary(&self.live, words.unwrap_or_default())
    }

    /// What is wrong with `brink.toml`, one line each.
    fn config_error(&self) -> Option<Diagnostic> {
        let Some(SettingsError::Config(error)) = &self.live.settings().error else {
            return None;
        };
        // `toml`'s `Display` renders a caret-annotated excerpt, which a
        // Problems row has no room for and the editor already shows.
        let message = match &**error {
            ConfigError::Toml { source, .. } => source.message().to_owned(),
            other => other.to_string(),
        };
        let span = error.span().unwrap_or_default();
        Some(Diagnostic {
            start: offset_u32(span.start),
            end: offset_u32(span.end),
            severity: Severity::Error,
            code: CONFIG_CODE.to_owned(),
            message,
        })
    }

    /// The config's diagnostics for the Problems panel: the error at its span,
    /// each warning at the file's start.
    fn config_diagnostics(&self) -> Vec<Diagnostic> {
        let mut rows = Vec::from_iter(self.config_error());
        let warnings = self.live.settings().notices();
        rows.extend(warnings.into_iter().map(|message| Diagnostic {
            start: 0,
            end: 0,
            severity: Severity::Warning,
            code: CONFIG_CODE.to_owned(),
            message,
        }));
        rows
    }
}

/// Whether a story file is outside the folder of the project that includes it.
/// Such a file is read-only.
#[must_use]
pub fn is_outside_include(path: &str) -> bool {
    Language::from_extension(path) == Some(Language::Ink) && is_outside_folder(path)
}

/// What is on disk at `path`, a path of the project at `root`.
fn read(root: &Path, outside: &OutsideAnswers, path: &str) -> Found {
    if is_outside_include(path) {
        return match outside.find(&root.to_string_lossy(), path) {
            OutsideFile::Text(text) => Found::Text(text),
            OutsideFile::Missing => Found::Missing,
            OutsideFile::Ask { .. } | OutsideFile::Refused { .. } => Found::NotAllowed(
                "You can allow it in Settings \u{25b8} Outside Folders".to_owned(),
            ),
        };
    }
    if Language::from_extension(path).is_some() && is_outside_folder(path) {
        return Found::NotAllowed("Open the folder that has both files in it".to_owned());
    }
    match std::fs::read_to_string(root.join(path)) {
        Ok(text) => Found::Text(text),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Found::Missing,
        Err(e) => Found::Unreadable(e.to_string()),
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

fn run(requests: &async_channel::Receiver<Request>, responses: &async_channel::Sender<Response>) {
    // `None` before the first project is open, and when one couldn't be opened.
    let mut project: Option<OpenProject> = None;
    let mut revision = 0_u64;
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
                Request::Open {
                    root,
                    entry,
                    outside,
                } => {
                    play = PlaySlot::default();
                    prose.send(crate::prose::thread::Job::Reset);
                    let opened = open(root, entry, outside);
                    project = None;
                    reopened = Some(opened.map(|(opened, new)| {
                        project = Some(new);
                        opened
                    }));
                }
                Request::SetOutsideAnswers(answers) => {
                    if let Some(project) = &mut project {
                        project.set_outside_answers(answers);
                        edited = true;
                    }
                }
                Request::OutsideFileChanged { path } => {
                    if let Some(project) = &mut project {
                        project.reread(&path);
                        edited = true;
                    }
                }
                Request::Edit {
                    path,
                    text,
                    revision: rev,
                } => {
                    if let Some(project) = &mut project {
                        project.set_text(&path, text);
                    }
                    revision = revision.max(rev);
                    edited = true;
                }
                Request::AddFile { path, text } => {
                    if let Some(project) = &mut project {
                        project.set_text(&path, text);
                    }
                    edited = true;
                }
                Request::SetConfig { path, text } => {
                    if let Some(project) = &mut project {
                        project.live.apply([Change::Folder(folder_of(&path))]);
                        project.set_text(&path, text);
                    }
                    edited = true;
                }
                Request::RemoveFile { path } | Request::ArtifactRemoved { path } => {
                    if let Some(project) = &mut project {
                        project.remove(&path);
                    }
                    edited = true;
                }
                Request::SetProseOptions { grammar: chosen } => grammar = chosen,
                Request::CheckGrammar { path, start, end } => {
                    grammar_checks.push((path, start, end));
                }
            }
        }

        // The files go before the first analysis: the studio lays them out
        // meanwhile, rather than showing nothing until it has run.
        if let Some(opened) = reopened {
            edited = true;
            if responses
                .send_blocking(Response::Opened(Box::new(opened)))
                .is_err()
            {
                return;
            }
        }

        // Only a real change produces an `Analyzed`. A drain carrying
        // nothing but queries must not emit one: `analyze` is memoized and
        // so nearly free, but the UI would repaint diagnostics on every
        // hover.
        if edited && let Some(project) = &project {
            let analyzed = analyze(project, revision);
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
            if let Some(project) = &project
                && project.checks_prose()
                && let QueryKind::Prose { path } = &kind
                && let Some(text) = crate::prose::ProseText::of(&project.live, path)
            {
                prose.send(crate::prose::thread::Job::Check {
                    text,
                    dictionary: project.dictionary(),
                    dialect: project.prose_dialect(),
                    grammar,
                    reply,
                });
                continue;
            }
            let result = match &mut project {
                Some(project) => crate::query::answer(&mut project.live, &kind),
                None => QueryResult::Unavailable,
            };
            // A dropped receiver just means the asker moved on.
            let _ = reply.send_blocking(result);
        }

        // Model checks after the queries, so a new one reads the text this
        // drain left. The prose thread runs them; the response that ends one
        // is what tells the editors to ask for their lints again.
        for (path, start, end) in grammar_checks {
            let text = project.as_ref().and_then(|project| {
                let text = crate::prose::ProseText::of(&project.live, &path)?;
                Some((project, text))
            });
            let outcome = match text {
                Some((project, text)) if project.checks_prose() => {
                    prose.send(crate::prose::thread::Job::CheckGrammar {
                        texts: text.touched(start, end),
                        path,
                        dictionary: project.dictionary(),
                        dialect: project.prose_dialect(),
                    });
                    continue;
                }
                Some(_) => crate::prose::ModelCheck::ProseOff,
                // No project, or a file it does not have, holds no prose.
                None => crate::prose::ModelCheck::NoProse,
            };
            if responses
                .send_blocking(Response::GrammarChecked { path, outcome })
                .is_err()
            {
                return;
            }
        }

        // The play session last: a start compiles what the edits above
        // produced.
        for (command, reply) in plays {
            let outcome = match &mut project {
                Some(project) => crate::play::run(&mut project.live, &mut play, command),
                None => PlayOutcome::unavailable(),
            };
            let _ = reply.send_blocking(outcome);
        }
    }
}

/// The folder a file is in, as a path of the project.
fn folder_of(path: &str) -> String {
    path.rsplit_once('/').map_or("", |(dir, _)| dir).to_owned()
}

/// The nearest folder above `path` with a `brink.toml`, or `root` itself.
fn project_folder(root: &Path, path: &str) -> String {
    let mut folder = folder_of(path);
    while !folder.is_empty() && !root.join(&folder).join(CONFIG_FILE_NAME).is_file() {
        folder = folder_of(&folder);
    }
    folder
}

/// Load every source file under `root`, and the project's `brink.toml`.
///
/// No analysis here: [`Opened`] carries only what was read, and is sent as soon
/// as it is. A large project's first analysis takes a second or more, and the
/// studio used to show nothing of the project — no files, no remembered place —
/// until it had run.
fn open(
    root: PathBuf,
    entry: Option<String>,
    outside: OutsideAnswers,
) -> Result<(Opened, OpenProject), String> {
    let started = Instant::now();

    let mut files = Vec::new();
    collect_sources(&root, &root, &mut files);
    files.sort();
    if files.is_empty() {
        return Err(format!("no .brink or .ink files under {}", root.display()));
    }
    if let Some(entry) = &entry
        && !files.contains(entry)
    {
        return Err(format!(
            "{entry} is not a story file under {}",
            root.display()
        ));
    }
    let mut sources = Vec::with_capacity(files.len());
    for key in &files {
        let text =
            std::fs::read_to_string(root.join(key)).map_err(|e| format!("reading {key}: {e}"))?;
        sources.push(text);
    }

    let folder = project_folder(&root, entry.as_ref().unwrap_or(&files[0]));
    let mut project = OpenProject::new(root.clone(), entry, outside);
    let texts = files.iter().zip(&sources);
    let texts = texts.map(|(path, text)| Change::OnDisk {
        path: path.clone(),
        found: Found::Text(text.clone()),
    });
    project.apply(texts.chain([Change::Folder(folder)]));

    let live = &project.live;
    let settings = live.settings();
    // What the config pointed at, so the mirror can hold it and the Binder can
    // list it.
    let artifacts = settings.reads.iter();
    let artifacts = artifacts.filter_map(|key| Some((key.clone(), live.text(key)?.to_owned())));
    let config = live.config_path();
    let problems = project.config_diagnostics().into_iter();
    let outlines = files.iter().map(|key| crate::query::scopes(live, key));
    let opened = Opened {
        entry: live.main_file(),
        name: project.config().and_then(|config| config.name.clone()),
        cast: project.config().map_or_else(Vec::new, |c| c.cast.clone()),
        warnings: problems
            .map(|d| format!("{config}: {}", d.message))
            .collect(),
        artifacts: artifacts.collect(),
        config_reads: settings.reads.clone(),
        config: project.config_file(),
        outlines: outlines.map(Option::unwrap_or_default).collect(),
        root,
        files,
        sources,
        elapsed_ms: started.elapsed().as_secs_f64() * 1e3,
    };
    Ok((opened, project))
}

/// Work out everything the UI mirrors.
fn analyze(project: &OpenProject, revision: u64) -> Analyzed {
    let started = Instant::now();
    let live = &project.live;
    let db = live.db();
    let files = crate::story::own_files(live);

    let mut kinds: BTreeMap<String, Kinds> = BTreeMap::new();
    let analysis = db.analysis();
    // ONE pass over the resolutions, grouped by file. Calling
    // `build_resolution_index` per file would rescan the whole list each
    // time — O(files x resolutions), quadratic in project size.
    for rref in &analysis.resolutions {
        let Some(info) = analysis.index.symbols.get(&rref.target) else {
            continue;
        };
        if db.is_library_file(rref.file) {
            // Never painted, so never worth shipping.
            continue;
        }
        let Some(path) = db.file_path(rref.file) else {
            continue;
        };
        kinds
            .entry(path.to_owned())
            .or_default()
            .insert(range_key(rref.range), info.kind);
    }

    let mut cues: BTreeMap<String, Vec<CueLine>> = BTreeMap::new();
    let mut prose: BTreeMap<String, Vec<(u32, u32)>> = BTreeMap::new();
    let mut diagnostics: BTreeMap<String, Vec<Diagnostic>> = BTreeMap::new();
    for (path, id) in &files {
        let lines = crate::cues::cue_lines(live, *id);
        if !lines.is_empty() {
            cues.insert(path.clone(), lines);
        }
        // The projection is salsa-memoized per segment, so an unchanged file
        // costs a lookup and an interval walk.
        let projection = db.projection(*id);
        let ranges = projection.map(|projection| crate::prose::read_ranges(&projection.spans));
        if let Some(ranges) = ranges.filter(|ranges| !ranges.is_empty()) {
            prose.insert(path.clone(), ranges);
        }
        let found = live.diagnostics(path).into_iter();
        let found: Vec<Diagnostic> = found
            .map(|problem| Diagnostic {
                start: problem.diagnostic.range.start().into(),
                end: problem.diagnostic.range.end().into(),
                severity: problem.severity,
                code: problem.diagnostic.code.as_str().to_owned(),
                message: problem.diagnostic.message,
            })
            .collect();
        if !found.is_empty() {
            diagnostics.insert(path.clone(), found);
        }
    }

    // The config's own problems, on the config's own path: the Problems
    // panel lists them beside the sources', and a click opens Settings.
    let rows = project.config_diagnostics();
    if !rows.is_empty() {
        diagnostics.insert(live.config_path(), rows);
    }

    let settings = live.settings();
    let config = project.config();
    let report = brink_ide::drafts::draft_glob_report(live);
    Analyzed {
        revision,
        diagnostics,
        kinds,
        cues,
        prose,
        drafts: brink_ide::drafts::draft_paths(live),
        closure: live.story_files().map(str::to_owned).collect(),
        entry: live.main_file(),
        name: config.and_then(|config| config.name.clone()),
        cast: config.map_or_else(Vec::new, |config| config.cast.clone()),
        config_warnings: settings.notices(),
        config_reads: settings.reads.clone(),
        outside: project.outside_files(),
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
        dialogue: settings.dialogue.clone(),
        dialogue_error: settings.dialogue_error.clone(),
        indent: settings
            .indent()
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
    fn open_tree(tree: &Tree) -> (OpenProject, Opened) {
        let (opened, project) = open(tree.0.clone(), None, OutsideAnswers::default())
            .expect("the fixture project must load");
        (project, opened)
    }

    /// Opening hands back the files and their outlines, for the pinned lines.
    #[test]
    fn opening_hands_back_the_files_and_their_outlines() {
        let tree = Tree::new(
            "prompt-open",
            &[
                ("brink.toml", "[project]\nentry = \"main.ink\"\n"),
                ("main.ink", "-> tale\n=== tale ===\nHello.\n-> DONE\n"),
            ],
        );
        let (project, opened) = open_tree(&tree);
        assert_eq!(opened.files, ["main.ink"]);
        assert_eq!(opened.outlines.len(), 1);
        assert!(
            opened.outlines[0]
                .iter()
                .any(|s| s.kind == crate::query::ScopeKind::Knot),
            "{:?}",
            opened.outlines
        );
        assert_eq!(opened.entry.as_deref(), Some("main.ink"));
        assert_eq!(story_files(&project), ["main.ink"]);
    }

    fn story_files(project: &OpenProject) -> Vec<&str> {
        project.live.story_files().collect()
    }

    #[test]
    fn the_stdlib_is_mounted_but_is_not_one_of_the_authors_files() {
        let tree = Tree::new(
            "std",
            &[("main.brink", "flow main() {\n  Hello. -> END\n}\n")],
        );
        let (project, opened) = open_tree(&tree);

        let db = project.live.db();
        let mounted: Vec<String> = db
            .library_file_ids()
            .filter_map(|id| db.file_path(id).map(str::to_owned))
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
        // The spike applied `AnalysisOptions::from_config`, which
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
        let (project, opened) = open_tree(&tree);

        assert_eq!(opened.entry.as_deref(), Some("start.ink"));
        assert_eq!(
            brink_ide::drafts::draft_paths(&project.live),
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
        let (project, _) = open_tree(&tree);
        let analyzed = analyze(&project, 7);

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
        let (mut project, _) = open_tree(&tree);
        assert!(analyze(&project, 1).diagnostics.contains_key("main.ink"));

        project.set_text("main.ink", "Hello.\n-> DONE\n".to_owned());
        let after = analyze(&project, 2);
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
        let (project, opened) = open_tree(&tree);
        assert_eq!(opened.files.len(), 2);
        let analyzed = analyze(&project, 1);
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
            outside: OutsideAnswers::default(),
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
        // Reveal in Program Explorer goes by these.
        assert!(model.debug_info);
        assert!(greet.disasm.iter().any(|line| line.src.is_some()));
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
        let (mut project, _) = open_tree(&tree);
        let _ = analyze(&project, 1);
        let at = offset_of(MAIN, "greet\n") + 1;
        let QueryResult::Definition(Some(loc)) = answer(
            &mut project.live,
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
        let (mut project, _) = open_tree(&tree);
        let _ = analyze(&project, 1);
        let QueryResult::Definition(Some(loc)) = answer(
            &mut project.live,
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
        let (mut project, _) = open_tree(&tree);
        let _ = analyze(&project, 1);
        let result = answer(
            &mut project.live,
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
            &mut project.live,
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
        let (mut project, _) = open_tree(&tree);
        let _ = analyze(&project, 1);
        // Asked from the declaration, with it included.
        let QueryResult::References(refs) = answer(
            &mut project.live,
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
            &mut project.live,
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
        let (mut project, _) = open_tree(&tree);
        let _ = analyze(&project, 1);
        let at = offset_of(MAIN, "greet\n") + 1;
        let QueryResult::PrepareRename(Some((start, end))) = answer(
            &mut project.live,
            &QueryKind::PrepareRename {
                path: "main.ink".to_owned(),
                offset: at,
            },
        ) else {
            panic!("a divert target is renameable");
        };
        assert_eq!(&MAIN[start as usize..end as usize], "greet");
        let prose = answer(
            &mut project.live,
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
        let (mut project, _) = open_tree(&tree);
        let _ = analyze(&project, 1);
        let QueryResult::Rename(Some(plan)) = answer(
            &mut project.live,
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
            project.set_text(path, text.clone());
        }
        let after = analyze(&project, 2);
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
        let (mut project, _) = open_tree(&tree);
        let _ = analyze(&project, 1);
        let src = "-> a\n=== a ===\nA.\n-> b\n=== b ===\nB.\n-> DONE\n";
        let QueryResult::Rename(Some(plan)) = answer(
            &mut project.live,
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
        let (mut project, _) = open_tree(&tree);
        let _ = analyze(&project, 1);
        let QueryResult::FoldingRanges(folds) = answer(
            &mut project.live,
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
        let (mut project, _) = open_tree(&tree);
        let _ = analyze(&project, 1);
        let QueryResult::FixesAt(fixes) = answer(
            &mut project.live,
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
        let (mut project, _) = open_tree(&tree);
        let _ = analyze(&project, 1);
        let offset = main.find("f1_k\n").expect("typed") + 4;
        let QueryResult::Completions(items) = answer(
            &mut project.live,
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
        let (mut project, _) = open_tree(&tree);
        let _ = analyze(&project, 1);
        let offset = main.find("le;").expect("typed") + 2;
        let QueryResult::Completions(items) = answer(
            &mut project.live,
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
        let (mut project, _) = open_tree(&tree);
        let _ = analyze(&project, 1);
        let QueryResult::Completions(items) = answer(
            &mut project.live,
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
        let (mut project, _) = open_tree(&tree);
        let _ = analyze(&project, 1);
        let source = "INCLUDE parts/a.ink\nINCLUDE pa\n-> DONE\n";
        let offset = source.find("pa\n").expect("typed") + 2;
        let QueryResult::Completions(items) = answer(
            &mut project.live,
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
        let (mut project, _) = open_tree(&tree);
        let analyzed = analyze(&project, 1);
        let QueryResult::FixOffers(offers) = answer(&mut project.live, &QueryKind::FixOffers)
        else {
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
            let (project, _) = open_tree(&tree);
            let analyzed = analyze(&project, 1);
            let rows = analyzed.diagnostics.get("main.ink");
            let shown: Vec<_> = rows.into_iter().flatten().map(|d| d.severity).collect();
            assert_eq!(shown, severities, "{level}");
            assert_eq!(
                crate::fixes::offers(&project.live).batchable,
                fixes,
                "{level}"
            );
            let report = crate::fixes::fix_all(&project.live, &FixScope::Project);
            assert_eq!(report.map(|r| r.applied), Some(fixes), "{level}");
        }
    }

    #[test]
    fn fix_all_answers_the_fixed_text_and_leaves_the_session_as_found() {
        let tree = fixable_tree("fix-all");
        let (mut project, _) = open_tree(&tree);
        let _ = analyze(&project, 1);
        let QueryResult::FixAll(report) = answer(
            &mut project.live,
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
        // The host owns the write, and its undo must not snapshot the fixed
        // text.
        assert_eq!(project.live.text("test.ink"), Some(FIXABLE));
        // A file scope naming an unknown file is Unavailable, not a panic.
        assert!(matches!(
            answer(
                &mut project.live,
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
        let (mut project, _) = open_tree(&tree);
        let _ = analyze(&project, 1);
        for (path, offset) in [("main.ink", 4), ("mod.brink", 5)] {
            let QueryResult::Refactors(found) = answer(
                &mut project.live,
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
                &mut project.live,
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
        let (mut project, _) = open_tree(&tree);
        let _ = analyze(&project, 1);
        let QueryResult::Formatted(Some(text)) = answer(
            &mut project.live,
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
        project.set_text("main.ink", text.clone());
        assert!(matches!(
            answer(
                &mut project.live,
                &QueryKind::Format {
                    path: "main.ink".to_owned()
                }
            ),
            QueryResult::Formatted(None)
        ));
        let QueryResult::Formatted(Some(text)) = answer(
            &mut project.live,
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
        let err = open(tree.0.clone(), None, OutsideAnswers::default())
            .err()
            .expect("no sources must be an error");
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
        let (_project, opened) = open_tree(&tree);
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
        let (project, opened) = open_tree(&tree);
        assert!(
            opened.config_reads.iter().any(|r| r == "build/host.json"),
            "the watcher follows it: {:?}",
            opened.config_reads
        );
        assert!(
            opened.artifacts.iter().any(|(p, _)| p == "build/host.json"),
            "and the mirror holds it like any file the config points at"
        );
        let analyzed = analyze(&project, 1);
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
        let (mut project, opened) = open_tree(&tree);
        assert!(
            opened.config_reads.iter().any(|r| r == "build/host.json"),
            "followed although it is not there yet: {:?}",
            opened.config_reads
        );
        let analyzed = analyze(&project, 1);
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
        project.set_text("build/host.json", MARKUP_B.to_owned());
        let analyzed = analyze(&project, 2);
        assert!(
            analyzed.config_warnings.is_empty(),
            "{:?}",
            analyzed.config_warnings
        );
        assert!(codes_in(&analyzed, "story.brink").contains(&"E164".to_owned()));

        // And it goes again (`Request::ArtifactRemoved`): the warning is
        // back and the manifest's checks with it are gone.
        project.remove("build/host.json");
        let analyzed = analyze(&project, 3);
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
        let (project, _opened) = open_tree(&tree);
        let analyzed = analyze(&project, 1);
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
        let (mut project, _opened) = open_tree(&tree);
        let QueryResult::DocumentSymbols(symbols) = crate::query::answer(
            &mut project.live,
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
        let (project, _opened) = open_tree(&tree);
        let analyzed = analyze(&project, 1);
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
        let (project, _opened) = open_tree(&plain);
        assert!(
            analyze(&project, 1).cues.is_empty(),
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
        let (project, _opened) = open_tree(&tree);
        let cues = analyze(&project, 1).cues;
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
        let (_project, opened) = open_tree(&tree);
        assert!(opened.artifacts.is_empty());
    }

    #[test]
    fn a_config_in_a_sub_folder_makes_that_folder_the_project() {
        let tree = Tree::new(
            "sub-folder",
            &[
                ("game/brink.toml", "[project]\nentry = \"start.ink\"\n"),
                ("game/start.ink", "INCLUDE act/one.ink\n-> one\n"),
                ("game/act/one.ink", "=== one ===\nHello.\n-> DONE\n"),
            ],
        );
        let (project, opened) = open_tree(&tree);
        assert_eq!(opened.entry.as_deref(), Some("game/start.ink"));
        assert_eq!(opened.config.expect("a config").path, "game/brink.toml");
        assert_eq!(analyze(&project, 1).diagnostics, BTreeMap::new());
        // An included file comes before the one that includes it.
        assert_eq!(
            story_files(&project),
            ["game/act/one.ink", "game/start.ink"]
        );
    }

    #[test]
    fn an_include_from_outside_the_folder_is_not_read() {
        let tree = Tree::new(
            "outside",
            &[
                ("shared.ink", "=== shared ===\n-> DONE\n"),
                ("game/main.ink", "INCLUDE ../shared.ink\n-> DONE\n"),
            ],
        );
        let root = tree.0.join("game");
        let (_, mut project) = open(
            root.clone(),
            Some("main.ink".to_owned()),
            OutsideAnswers::default(),
        )
        .expect("it opens");
        let analyzed = analyze(&project, 1);
        let found = &analyzed.diagnostics.get("main.ink").expect("an error")[0];
        assert_eq!(found.code, "E202");
        assert!(found.message.contains("Outside Folders"), "{found:?}");
        let folder = tree.0.to_string_lossy().into_owned();
        let asked = BTreeSet::from([folder.clone()]);
        assert_eq!(analyzed.outside.asked, asked);
        assert_eq!(analyzed.outside.allowed, BTreeMap::new());

        // Once the author allows it, it's part of the story, and is followed.
        // Nothing can be renamed in it, because it's read-only.
        let mut answers = OutsideAnswers::default();
        answers.set(&root.to_string_lossy(), &folder, true);
        project.set_outside_answers(answers.clone());
        let analyzed = analyze(&project, 2);
        assert_eq!(analyzed.diagnostics, BTreeMap::new());
        assert_eq!(analyzed.outside.asked, BTreeSet::new());
        assert_eq!(analyzed.closure, ["../shared.ink", "main.ink"]);
        let text = "INCLUDE ../shared.ink\n-> shared\n";
        project.apply([Change::OnDisk {
            path: "main.ink".to_owned(),
            found: Found::Text(text.to_owned()),
        }]);
        let rename = QueryKind::Rename {
            path: "main.ink".to_owned(),
            offset: offset_of(text, "-> shared") + 4,
            new_name: "other".to_owned(),
        };
        let QueryResult::Rename(Some(plan)) = answer(&mut project.live, &rename) else {
            panic!("the rename must be computable");
        };
        assert!(!plan.is_safe());
        assert!(
            plan.refused
                .is_some_and(|why| why.contains("../shared.ink"))
        );
        std::fs::write(tree.0.join("shared.ink"), "New.\n").expect("can write");
        project.reread("../shared.ink");
        let allowed = analyze(&project, 3).outside.allowed;
        let text = Some("New.\n".to_owned());
        assert_eq!(
            Vec::from_iter(allowed),
            [("../shared.ink".to_owned(), text)]
        );

        answers.set(&root.to_string_lossy(), &folder, false);
        project.set_outside_answers(answers);
        let analyzed = analyze(&project, 4);
        assert_eq!(analyzed.outside, OutsideFiles::default());
        assert_eq!(codes_in(&analyzed, "main.ink"), ["E024", "E202"]);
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
        let (mut project, opened) = open_tree(&tree);
        assert_eq!(
            opened.config.as_ref().map(|c| c.path.as_str()),
            Some("brink.toml")
        );
        assert!(
            !opened.files.iter().any(|f| f == "brink.toml"),
            "the config is not a source"
        );
        assert_eq!(project.live.main_file().as_deref(), Some("start.ink"));
        assert_eq!(story_files(&project), ["start.ink"]);

        // Repoint the entry and drop `drafts`: the closure moves, and the
        // draft mark goes.
        project.set_text(
            "brink.toml",
            "[project]\nentry = \"other.ink\"\n".to_owned(),
        );
        assert_eq!(project.live.main_file().as_deref(), Some("other.ink"));
        assert_eq!(story_files(&project), ["other.ink"]);
        assert!(brink_ide::drafts::draft_paths(&project.live).is_empty());
        let analyzed = analyze(&project, 3);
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
        let (mut project, _) = open_tree(&tree);
        project.set_text("brink.toml", "[project]\nentry = \"start.ink\n".to_owned());
        assert!(project.config_error().is_some());
        assert_eq!(
            project.live.main_file().as_deref(),
            Some("start.ink"),
            "the last good config stays applied while the text is broken"
        );
        assert_eq!(story_files(&project), ["start.ink"]);
        let analyzed = analyze(&project, 4);
        let rows = analyzed
            .diagnostics
            .get("brink.toml")
            .expect("the parse error is a Problems row on the config's path");
        assert_eq!(rows.len(), 1, "{rows:?}");
        assert_eq!(rows[0].severity, Severity::Error);
        assert_eq!(rows[0].code, CONFIG_CODE);

        // And it clears with the next parse that succeeds.
        project.set_text(
            "brink.toml",
            "[project]\nentry = \"start.ink\"\n".to_owned(),
        );
        assert!(project.config_error().is_none());
        assert!(!analyze(&project, 5).diagnostics.contains_key("brink.toml"));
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
        let (project, _) = open_tree(&tree);
        let analyzed = analyze(&project, 1);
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
