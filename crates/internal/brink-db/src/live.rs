//! A project that is open (`docs/live-project-plan.md`).
//!
//! A program tells a [`LiveProject`] what changed and then asks it for errors,
//! names or the compiled story. What it holds is the text of the files, saved
//! and unsaved, and the program's own settings. The rest is worked out from
//! those after every batch of changes, so a project that has been edited all day
//! gives the same answers as one that was just opened. The exceptions are the
//! last good versions, which exist to remember.
//!
//! Files have `/`-separated paths. They start at the project's folder, which is
//! the one `brink.toml` is in or, without one, the main file's. A program that has
//! a larger folder open can have them start there ([`Change::Folder`]).

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::panic::AssertUnwindSafe;
use std::sync::Arc;

use brink_analyzer::AnalysisResult;
use brink_environment::{
    ConfigFile, Environment, LintPolicy, OptionOverrides, Settings, SettingsError,
    compute_relative_path, effective_severity, is_outside_folder, main_files, native_module_path,
    resolve_config_path, resolve_include_path, root_relative_key, stdlib_library,
};
use brink_ir::{
    Diagnostic, DiagnosticCode, DialogueDialect, FileId, Severity, SymbolIndex, SymbolInfo,
    SymbolKind,
};
use brink_project_config::{CONFIG_FILE_NAME, ConfigError};
use brink_source_tree::Language;

use crate::queries::is_source_file;
use crate::{CompileProduct, FileDiagnostics, LirProduct, ProjectDb, partition_diagnostics};

/// What a program found where a file should be.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Found {
    Text(String),
    /// There is no such file.
    Missing,
    /// There is one, but it can't be read, for this reason.
    Unreadable(String),
    /// It's outside the project's folder, and the author hasn't allowed that.
    /// Says how to, in a sentence for the end of the error.
    NotAllowed(String),
}

impl Found {
    fn text(&self) -> Option<&str> {
        match self {
            Self::Text(text) => Some(text),
            Self::Missing | Self::Unreadable(_) | Self::NotAllowed(_) => None,
        }
    }
}

/// Something that happened to a project.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Change {
    /// What is on disk now. Also the answer for one of the
    /// [needed files](LiveProject::needed_files).
    OnDisk { path: String, found: Found },
    /// The author typed: the whole new text of the file.
    Edited { path: String, text: String },
    /// The program wrote this text to disk because the author saved.
    Saved { path: String, text: String },
    /// The author closed the file, and doesn't want what isn't saved.
    Closed { path: String },
    /// The story's main file, or `None` for the one `brink.toml` names.
    MainFile(Option<String>),
    /// The program's own settings, which go on top of `brink.toml`'s.
    Overrides(OptionOverrides),
    /// The path of `brink.toml` to show people, which is longer than its name
    /// when the program knows where the project's folder is.
    ConfigShownAs(String),
    /// The project's folder, when paths start at a folder above it. Empty if they
    /// start there.
    Folder(String),
    /// The program's own dialogue conventions, in place of the ones
    /// `brink.toml` declares. `None` goes back to those.
    Dialogue(Option<DialogueDialect>),
}

/// Something wrong with a story.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    pub diagnostic: Diagnostic,
    /// How bad it is with the project's settings.
    pub severity: Severity,
}

impl Problem {
    fn new(diagnostic: Diagnostic, lints: &LintPolicy) -> Option<Self> {
        let severity = effective_severity(diagnostic.code, lints)?;
        Some(Self {
            diagnostic,
            severity,
        })
    }
}

/// Why there is nothing to compile.
#[derive(Debug, thiserror::Error)]
pub enum Blocked<'a> {
    #[error("the story has no main file")]
    NoMainFile,
    /// A file that has to be there isn't, or can't be read.
    #[error("{0}")]
    File(String),
    /// The program hasn't said yet what is in these files.
    #[error("files that haven't been loaded: {}", .0.join(", "))]
    NeedsFiles(Vec<&'a str>),
    #[error(transparent)]
    Settings(&'a SettingsError),
}

/// One file. Either of its texts may be there without the other: a new file
/// hasn't been saved, and most files have no unsaved edits.
#[derive(Debug, Clone, Default)]
struct Document {
    saved: Option<Found>,
    unsaved: Option<Unsaved>,
    /// The project's names before the text got syntax errors, if it has some.
    last_good: Option<Arc<SymbolIndex>>,
}

#[derive(Debug, Clone)]
struct Unsaved {
    text: String,
    /// What was on disk when the author started on this text.
    started_from: Option<Found>,
}

impl Document {
    fn saved_text(&self) -> Option<&str> {
        self.saved.as_ref().and_then(Found::text)
    }

    fn text(&self) -> Option<&str> {
        match &self.unsaved {
            Some(unsaved) => Some(&unsaved.text),
            None => self.saved_text(),
        }
    }

    /// What is on disk changed.
    fn on_disk(&mut self, found: Found) {
        if let Some(unsaved) = &mut self.unsaved
            && unsaved.started_from.is_none()
        {
            unsaved.started_from = Some(found.clone());
        }
        self.saved = Some(found);
        self.drop_edits_that_are_saved();
    }

    fn edit(&mut self, text: String) {
        match &mut self.unsaved {
            Some(unsaved) => unsaved.text = text,
            None => {
                self.unsaved = Some(Unsaved {
                    text,
                    started_from: self.saved.clone(),
                });
            }
        }
        self.drop_edits_that_are_saved();
    }

    /// The author saved `text`. They may have typed more since.
    fn save(&mut self, text: String) {
        let found = Found::Text(text);
        if let Some(unsaved) = &mut self.unsaved {
            unsaved.started_from = Some(found.clone());
        }
        self.saved = Some(found);
        self.drop_edits_that_are_saved();
    }

    fn drop_edits_that_are_saved(&mut self) {
        if let Some(unsaved) = &self.unsaved
            && self.saved_text() == Some(unsaved.text.as_str())
        {
            self.unsaved = None;
        }
    }

    fn has_conflict(&self) -> bool {
        self.unsaved
            .as_ref()
            .is_some_and(|unsaved| unsaved.started_from != self.saved)
    }
}

/// The project's folder, as a path. Empty if that's where paths start.
#[derive(Debug, Clone)]
struct Root(String);

impl Root {
    fn config_path(&self) -> String {
        match self.0.as_str() {
            "" => CONFIG_FILE_NAME.to_owned(),
            root => format!("{root}/{CONFIG_FILE_NAME}"),
        }
    }

    /// Whether a path leads out of the folder.
    fn is_outside(&self, path: &str) -> bool {
        let has_drive = path.as_bytes().get(1) == Some(&b':');
        let inside = || path.strip_prefix(&self.0)?.strip_prefix('/');
        path == ".."
            || path.starts_with("../")
            || path.starts_with('/')
            || has_drive
            || (!self.0.is_empty() && inside().is_none())
    }

    /// Whether an `INCLUDE` may name a path at all. Outside the folder only story
    /// files can be read, whatever else `brink.toml` names there.
    fn can_include(&self, path: &str) -> bool {
        !self.is_outside(path) || Language::from_extension(path) == Some(Language::Ink)
    }
}

/// A project that is open. See the [module's documentation](self).
pub struct LiveProject {
    root: Root,
    documents: BTreeMap<String, Arc<Document>>,
    overrides: OptionOverrides,
    config_shown_as: Option<String>,
    /// The main file the program chose, if it did.
    chosen_main: Option<String>,
    /// The dialogue conventions the program chose, if it did.
    chosen_dialogue: Option<DialogueDialect>,
    settings: Arc<Settings>,
    /// The last text of `brink.toml` that could be read as one.
    valid_config: Option<String>,
    /// Every file the project has a use for, in it or not.
    referenced: BTreeSet<String>,
    db: ProjectDb,
}

impl Default for LiveProject {
    fn default() -> Self {
        Self::new()
    }
}

/// A project as it was at one moment, to ask questions on another thread while
/// the project itself changes.
pub struct Snapshot(LiveProject);

impl Snapshot {
    /// Ask something. `None` if the project changed before there was an answer: a
    /// change stops the question and waits until it has stopped.
    ///
    /// This uses up the snapshot, because a change would wait forever for one
    /// that is kept. For the same reason `question` can't wait for something that
    /// the thread with the project does.
    pub fn ask<T>(self, question: impl FnOnce(&LiveProject) -> T) -> Option<T> {
        // Nothing of the snapshot is used after a panic.
        salsa::Cancelled::catch(AssertUnwindSafe(move || question(&self.0))).ok()
    }
}

/// What has to be worked out again after some changes.
#[derive(Default)]
struct Stale {
    /// The files whose text may be different.
    texts: BTreeSet<String>,
    settings: bool,
    /// Which files are in the project.
    members: bool,
}

impl LiveProject {
    /// A project without files. It needs a `brink.toml` first: answer with
    /// [`Found::Missing`] if there isn't one.
    #[must_use]
    pub fn new() -> Self {
        let mut db = ProjectDb::new();
        db.set_library(stdlib_library(None));
        let mut project = Self {
            documents: BTreeMap::new(),
            overrides: OptionOverrides::default(),
            config_shown_as: None,
            root: Root(String::new()),
            chosen_main: None,
            chosen_dialogue: None,
            settings: Arc::default(),
            valid_config: None,
            referenced: BTreeSet::new(),
            db,
        };
        project.apply([]);
        project
    }

    /// The project as it is now, to ask questions on another thread.
    #[must_use]
    pub fn snapshot(&self) -> Snapshot {
        Snapshot(Self {
            root: self.root.clone(),
            documents: self.documents.clone(),
            overrides: self.overrides.clone(),
            config_shown_as: self.config_shown_as.clone(),
            chosen_main: self.chosen_main.clone(),
            chosen_dialogue: self.chosen_dialogue.clone(),
            settings: Arc::clone(&self.settings),
            valid_config: self.valid_config.clone(),
            referenced: self.referenced.clone(),
            db: self.db.snapshot(),
        })
    }

    /// Take in what happened, all at once: nothing is checked in between.
    pub fn apply(&mut self, changes: impl IntoIterator<Item = Change>) {
        let mut stale = Stale::default();
        for change in changes {
            match change {
                Change::OnDisk { path, found } => {
                    self.document(&path, &mut stale).on_disk(found);
                }
                Change::Edited { path, text } => self.document(&path, &mut stale).edit(text),
                Change::Saved { path, text } => self.document(&path, &mut stale).save(text),
                Change::Closed { path } => self.document(&path, &mut stale).unsaved = None,
                Change::MainFile(main) => {
                    self.chosen_main = main.map(|path| normalize(&path));
                    stale.members = true;
                }
                Change::Overrides(overrides) => {
                    self.overrides = overrides;
                    stale.settings = true;
                }
                Change::ConfigShownAs(path) => {
                    self.config_shown_as = Some(path);
                    stale.settings = true;
                }
                Change::Folder(folder) => {
                    let root = (!folder.is_empty()).then(|| folder.clone());
                    self.db.set_native_root(root.clone());
                    self.db.set_ink_root(root);
                    self.root = Root(folder);
                    self.valid_config = None;
                    stale.settings = true;
                }
                Change::Dialogue(dialogue) => {
                    self.chosen_dialogue = dialogue;
                    stale.settings = true;
                }
            }
        }
        self.settle(stale);
    }

    fn document(&mut self, path: &str, stale: &mut Stale) -> &mut Document {
        let path = normalize(path);
        stale.texts.insert(path.clone());
        Arc::make_mut(self.documents.entry(path).or_default())
    }

    // ── Files ────────────────────────────────────────────────────────

    /// The files that the project has a use for, and that the program hasn't said
    /// what is on disk for. Loading a project is answering with
    /// [`Change::OnDisk`] until there are none.
    pub fn needed_files(&self) -> impl Iterator<Item = &str> {
        let is_known = |path: &String| {
            let document = self.documents.get(path);
            document.is_some_and(|document| document.saved.is_some())
        };
        (self.referenced.iter())
            .filter(move |path| !is_known(path))
            .map(String::as_str)
    }

    /// Every file that the project has a use for, whether it exists or not.
    /// Apart from the project's folder, these are the ones to watch.
    pub fn referenced_files(&self) -> impl Iterator<Item = &str> {
        self.referenced.iter().map(String::as_str)
    }

    /// The project's folder, as a path. Empty if that's where paths start.
    #[must_use]
    pub fn folder(&self) -> &str {
        &self.root.0
    }

    /// The path of the project's `brink.toml`, whether there is one or not.
    #[must_use]
    pub fn config_path(&self) -> String {
        self.root.config_path()
    }

    fn shown_config_path(&self) -> String {
        let shown_as = self.config_shown_as.clone();
        shown_as.unwrap_or_else(|| self.config_path())
    }

    /// The path and the current text of every file the program has told about, in
    /// the story or not.
    pub fn texts(&self) -> impl Iterator<Item = (&str, &str)> {
        let files = self.documents.iter();
        files.filter_map(|(path, document)| Some((path.as_str(), document.text()?)))
    }

    /// The current text of a file: the unsaved one if there is one.
    #[must_use]
    pub fn text(&self, path: &str) -> Option<&str> {
        self.documents.get(path)?.text()
    }

    /// Whether the author can't change a file here: one of the standard library,
    /// or one outside the project's folder, which another project could be using
    /// too.
    #[must_use]
    pub fn is_read_only(&self, path: &str) -> bool {
        let id = self.db.file_id(path);
        if id.is_some_and(|id| self.db.is_library_file(id)) {
            return true;
        }
        // A program can also give every file of its project an absolute path.
        let is_absolute = is_outside_folder(path) && !path.starts_with("../");
        is_outside_folder(path)
            && (!is_absolute || self.texts().any(|(own, _)| !is_outside_folder(own)))
    }

    /// The files with edits that aren't saved.
    pub fn unsaved_files(&self) -> impl Iterator<Item = &str> {
        self.documents
            .iter()
            .filter(|(_, document)| document.unsaved.is_some())
            .map(|(path, _)| path.as_str())
    }

    /// The files that have unsaved edits and were also changed or deleted on
    /// disk. Saving or closing one settles it.
    pub fn conflicts(&self) -> impl Iterator<Item = &str> {
        self.documents
            .iter()
            .filter(|(_, document)| document.has_conflict())
            .map(|(path, _)| path.as_str())
    }

    /// The same project without the edits that aren't saved: to export, or to
    /// try out a change.
    #[must_use]
    pub fn saved_copy(&self) -> Self {
        let mut copy = Self::new();
        let files = self.documents.iter().filter_map(|(path, document)| {
            Some(Change::OnDisk {
                path: path.clone(),
                found: document.saved.clone()?,
            })
        });
        let shown_as = self.config_shown_as.clone().map(Change::ConfigShownAs);
        copy.apply(files.chain(shown_as).chain([
            Change::Folder(self.root.0.clone()),
            Change::MainFile(self.chosen_main.clone()),
            Change::Overrides(self.overrides.clone()),
            Change::Dialogue(self.chosen_dialogue.clone()),
        ]));
        copy
    }

    /// Everything the story is compiled from, as one value. The edits that
    /// aren't saved are in it. Its paths start at the project's folder.
    #[must_use]
    pub fn environment(&self) -> Environment {
        let config = self.config_path();
        let key = |path: &str| match self.root.0.as_str() {
            "" => path.to_owned(),
            _ => compute_relative_path(&config, path),
        };
        let members = self.db.file_ids().filter_map(|id| self.db.file_path(id));
        let members = members.chain(self.referenced_files());
        let files = members.filter_map(|path| Some((key(path), self.text(path)?.to_owned())));
        let main = self.main_file().map_or_else(String::new, |main| key(&main));
        Environment::new(main, files.collect(), self.overrides.clone())
    }

    /// The project that an [`Environment`] was made from. A file it doesn't have
    /// doesn't exist.
    #[must_use]
    pub fn from_environment(environment: &Environment) -> Self {
        let mut project = Self::new();
        let files = environment.source_keys().filter_map(|path| {
            Some(Change::OnDisk {
                path: path.to_owned(),
                found: Found::Text(environment.source_text(path)?.into_owned()),
            })
        });
        project.apply(files.chain([
            Change::MainFile(Some(environment.entry.clone()).filter(|main| !main.is_empty())),
            Change::Overrides(environment.overrides.clone()),
        ]));
        project.load(|_| Found::Missing);
        project
    }

    /// Answer for the files that the project needs, until it needs no more.
    pub fn load(&mut self, mut find: impl FnMut(&str) -> Found) {
        loop {
            let answer = |path: &str| Change::OnDisk {
                path: path.to_owned(),
                found: find(path),
            };
            let answers: Vec<Change> = self.needed_files().map(answer).collect();
            if answers.is_empty() {
                return;
            }
            self.apply(answers);
        }
    }

    // ── Answers ──────────────────────────────────────────────────────

    /// The settings in use. While `brink.toml` can't be read, they are the last
    /// ones that could, and [`Settings::error`] says what is wrong with it.
    #[must_use]
    pub fn settings(&self) -> &Settings {
        &self.settings
    }

    /// The path of the story's main file.
    #[must_use]
    pub fn main_file(&self) -> Option<String> {
        self.chosen_main
            .clone()
            .or_else(|| self.configured_main_file())
    }

    /// The path of the main file that `brink.toml` names.
    #[must_use]
    pub fn configured_main_file(&self) -> Option<String> {
        let main = self.settings.config.as_ref()?.entry.as_deref()?;
        Some(resolve_config_path(&self.config_path(), main))
    }

    /// The paths of the files that the story is compiled from. None if it has no
    /// main file.
    pub fn story_files(&self) -> impl Iterator<Item = &str> {
        let files = self.db.compilation_closure().into_iter();
        files.filter_map(|id| self.db.file_path(id))
    }

    /// The project's [names](ProjectDb::names), for completion and the like. A
    /// syntax error can hide what comes after it, so they include what a file with
    /// one declared before it had it.
    #[must_use]
    pub fn names(&self) -> Cow<'_, AnalysisResult> {
        let names = self.db.names();
        let mut lost: Vec<&SymbolInfo> = Vec::new();
        for (path, document) in &self.documents {
            let (Some(id), Some(before)) = (self.db.file_id(path), &document.last_good) else {
                continue;
            };
            if !self.db.has_syntax_errors(id) {
                continue;
            }
            lost.extend(before.symbols.values().filter(|symbol| {
                symbol.file == id
                    && !matches!(symbol.kind, SymbolKind::Param | SymbolKind::Temp)
                    && !names.index.by_name.contains_key(&symbol.name)
            }));
        }
        if lost.is_empty() {
            return Cow::Borrowed(names);
        }
        lost.sort_by_key(|symbol| (symbol.file, symbol.range.start()));
        let mut names = names.clone();
        let index = Arc::make_mut(&mut names.index);
        for symbol in lost {
            let same_name = index.by_name.entry(symbol.name.clone()).or_default();
            same_name.push(symbol.id);
            index.symbols.insert(symbol.id, symbol.clone());
        }
        Cow::Owned(names)
    }

    /// Everything wrong with a file of the project, without what the author has
    /// turned off.
    #[must_use]
    pub fn diagnostics(&self, path: &str) -> Vec<Problem> {
        let Some(id) = self.db.file_id(path) else {
            return Vec::new();
        };
        if self.never_had_settings() {
            return Vec::new();
        }
        let source = self.db.source(id).unwrap_or_default();
        let lowering = self.db.file_diagnostics(id).unwrap_or_default();
        // The file's own come first, and then its share of the project's.
        let all = self.db.diagnostics(id).unwrap_or_default();
        let analysis = all.get(lowering.len()..).unwrap_or_default();
        let suppressions = self.db.suppressions(id);
        let file = suppressions.map(|suppressions| FileDiagnostics {
            file: id,
            source,
            suppressions,
            lowering,
        });
        let lints = &self.settings.options.lints;
        let (errors, warnings) =
            partition_diagnostics(file.as_slice(), analysis, self.all_disabled(), lints);
        let found = errors.into_iter().chain(warnings);
        found
            .chain(self.file_errors(id))
            .filter_map(|diagnostic| Problem::new(diagnostic, lints))
            .collect()
    }

    /// How bad each of these is with the project's settings.
    #[must_use]
    pub fn with_severity(&self, diagnostics: Vec<Diagnostic>) -> Vec<Problem> {
        let lints = &self.settings.options.lints;
        let problem = |diagnostic| Problem::new(diagnostic, lints);
        diagnostics.into_iter().filter_map(problem).collect()
    }

    /// Whether the main file turns off every check of the story.
    fn all_disabled(&self) -> bool {
        let main = self.db.entry().and_then(|main| self.db.suppressions(main));
        main.is_some_and(|suppressions| suppressions.disable_all)
    }

    /// Everything wrong with every file of the project, in the order of their
    /// paths.
    #[must_use]
    pub fn all_diagnostics(&self) -> Vec<Problem> {
        let files = self.db.file_ids();
        let files = files.filter(|id| !self.db.is_library_file(*id));
        let paths: BTreeSet<&str> = files.filter_map(|id| self.db.file_path(id)).collect();
        paths
            .into_iter()
            .flat_map(|path| self.diagnostics(path))
            .collect()
    }

    /// Whether there is a story to compile, and why not. One with errors in it
    /// is ready.
    pub fn check_ready(&self) -> Result<(), Blocked<'_>> {
        if let Some(error) = &self.settings.error {
            return Err(Blocked::Settings(error));
        }
        let needed: Vec<&str> = self.needed_files().collect();
        if !needed.is_empty() {
            return Err(Blocked::NeedsFiles(needed));
        }
        let main = self.main_file().ok_or(Blocked::NoMainFile)?;
        if self.db.entry().is_none() {
            return Err(Blocked::File(self.why_not(&main)));
        }
        match self.unreadable_part(&main) {
            Some(path) => Err(Blocked::File(self.why_not(path))),
            None => Ok(()),
        }
    }

    /// Compile the story, with the edits that aren't saved.
    pub fn compile(&self) -> Result<CompileProduct, Blocked<'_>> {
        self.check_ready()?;
        let product = self.db.story_data().ok_or(Blocked::NoMainFile)?;
        let mut product = product.clone();
        product.errors.extend(self.story_file_errors());
        if !product.errors.is_empty() {
            product.story = None;
        }
        Ok(product)
    }

    /// The story's program with its containers laid out as ink's compiler does
    /// it, for writing it as ink JSON. Its errors are the ones of
    /// [`compile`](Self::compile), minus any about brink's own format.
    pub fn ink_layout(&self) -> Result<LirProduct, Blocked<'_>> {
        self.check_ready()?;
        let product = self.db.ink_layout().ok_or(Blocked::NoMainFile)?;
        let mut product = product.clone();
        product.errors.extend(self.story_file_errors());
        if !product.errors.is_empty() {
            product.program = None;
        }
        Ok(product)
    }

    /// [`Self::file_errors`] of every file in the story.
    fn story_file_errors(&self) -> Vec<Diagnostic> {
        let files = self.db.compilation_closure();
        files
            .into_iter()
            .flat_map(|id| self.file_errors(id))
            .collect()
    }

    /// The project's files and everything worked out from them.
    #[must_use]
    pub fn db(&self) -> &ProjectDb {
        &self.db
    }

    /// A file of the story that can't be read and that no `INCLUDE` names: every
    /// `.brink` file in the folder is part of a `.brink` story.
    fn unreadable_part(&self, main: &str) -> Option<&str> {
        let is_native = |path: &str| Language::of(path) == Language::Native;
        if !is_native(main) || self.settings.config.is_none() {
            return None;
        }
        let mut unreadable = self.documents.iter().filter(|(path, document)| {
            let found = document.saved.as_ref();
            is_native(path)
                && !self.root.is_outside(path)
                && document.text().is_none()
                && matches!(found, Some(Found::Unreadable(_)))
        });
        unreadable.next().map(|(path, _)| path.as_str())
    }

    /// The program's own settings, which go on top of `brink.toml`'s.
    #[must_use]
    pub fn overrides(&self) -> &OptionOverrides {
        &self.overrides
    }

    /// Why there is no text at a path.
    fn why_not(&self, path: &str) -> String {
        let document = self.documents.get(path);
        match document.and_then(|document| document.saved.as_ref()) {
            Some(Found::Unreadable(reason)) => format!("can't read `{path}`: {reason}"),
            Some(Found::NotAllowed(how_to)) => {
                format!("`{path}` is outside the project's folder. {how_to}")
            }
            Some(Found::Missing | Found::Text(_)) | None => format!("there is no file `{path}`"),
        }
    }

    /// What is wrong with a file because of the other files it names.
    fn file_errors(&self, id: FileId) -> Vec<Diagnostic> {
        let mut errors = self.include_errors(id);
        errors.extend(self.use_errors(id));
        errors
    }

    /// The `use`s in a `.brink` file that is a project by itself.
    fn use_errors(&self, id: FileId) -> Vec<Diagnostic> {
        let is_native = |path: &str| Language::of(path) == Language::Native;
        if self.settings.config.is_some()
            || self.db.is_library_file(id)
            || !self.db.file_path(id).is_some_and(is_native)
        {
            return Vec::new();
        }
        let own = self.db.file_path(id);
        let own =
            own.map(|path| native_module_path(&root_relative_key(self.db.native_root(), path)));
        let imports = self.db.hir(id).map_or(&[][..], |hir| &hir.imports);
        let others = imports.iter().filter(|import| {
            import.module.split("::").next() == Some("story")
                && Some(&import.module) != own.as_ref()
        });
        let code = DiagnosticCode::E204;
        others
            .map(|import| Diagnostic {
                file: id,
                range: import.module_range,
                message: format!(
                    "{}. Create one in the folder where the project starts; it can be empty",
                    code.title()
                ),
                code,
            })
            .collect()
    }

    /// The `INCLUDE`s in a file that can't work because of the file they name.
    fn include_errors(&self, id: FileId) -> Vec<Diagnostic> {
        let (Some(hir), Some(path)) = (self.db.hir(id), self.db.file_path(id)) else {
            return Vec::new();
        };
        let mut errors = Vec::new();
        for site in &hir.includes {
            if site.file_path.is_empty() {
                continue;
            }
            let Some(target) = self.db.resolve_include(id, &site.file_path) else {
                continue;
            };
            let found = self.documents.get(&target).and_then(|document| {
                if document.unsaved.is_some() {
                    return None;
                }
                document.saved.as_ref()
            });
            let written = &site.file_path;
            let (code, reason) = match found {
                Some(Found::Missing) => {
                    let reason = self
                        .moved_include_hint(path, &target, written)
                        .unwrap_or_else(|| self.why_not(&target));
                    (DiagnosticCode::E202, reason)
                }
                Some(Found::NotAllowed(_) | Found::Unreadable(_)) => {
                    (DiagnosticCode::E202, self.why_not(&target))
                }
                _ if !self.root.can_include(&target) => {
                    let reason = "outside the project's folder, only `.ink` files can be included";
                    (DiagnosticCode::E202, reason.to_owned())
                }
                _ if self.includes_itself(id, &target) => (
                    DiagnosticCode::E203,
                    format!("`{target}` includes this file"),
                ),
                _ => continue,
            };
            errors.push(Diagnostic {
                file: id,
                range: site.path_range,
                message: format!("{}: {reason}", code.title()),
                code,
            });
        }
        errors
    }

    /// For an `INCLUDE` path that starts at the folder of the file it's in, as
    /// it did in brink once, what to write instead.
    fn moved_include_hint(&self, from: &str, target: &str, written: &str) -> Option<String> {
        let nearby = resolve_include_path(from, written);
        if nearby == target || self.text(&nearby).is_none() {
            return None;
        }
        let main = self.db.main_path(self.db.file_id(from)?)?;
        let path = crate::compute_relative_path(main, &nearby);
        Some(format!(
            "paths start at the folder of `{main}`, so write `INCLUDE {path}`"
        ))
    }

    /// The files that [`Self::moved_include_hint`] looks for.
    fn nearby_files(&self) -> BTreeSet<String> {
        let mut nearby = BTreeSet::new();
        for id in self.db.file_ids() {
            let (Some(hir), Some(path)) = (self.db.hir(id), self.db.file_path(id)) else {
                continue;
            };
            for site in hir
                .includes
                .iter()
                .filter(|site| !site.file_path.is_empty())
            {
                let target = self.db.resolve_include(id, &site.file_path);
                let saved = target
                    .and_then(|target| self.documents.get(&target))
                    .and_then(|document| document.saved.as_ref());
                if saved == Some(&Found::Missing) {
                    nearby.insert(resolve_include_path(path, &site.file_path));
                }
            }
        }
        nearby.retain(|path| !self.root.is_outside(path));
        nearby
    }

    fn includes_itself(&self, id: FileId, target: &str) -> bool {
        let target = self.db.file_id(target);
        target.is_some_and(|target| self.db.reachable_from(target).contains(&id))
    }

    /// Whether `brink.toml` has been broken ever since the project was opened.
    /// What the files should mean isn't known, so neither is what's wrong.
    fn never_had_settings(&self) -> bool {
        self.settings.config.is_none() && self.settings.error.is_some()
    }

    // ── Working out the rest ─────────────────────────────────────────

    fn settle(&mut self, mut stale: Stale) {
        let config = self.config_path();
        let reads_changed = (self.settings.reads.iter().map(String::as_str))
            .chain([config.as_str()])
            .any(|path| stale.texts.contains(path));
        if stale.settings || reads_changed {
            self.settle_settings();
            // It says which file is the main one, and whether `.brink` files
            // belong together.
            stale.members = true;
        }
        for path in &stale.texts {
            stale.members |= self.settle_text(path);
        }
        if stale.members {
            self.settle_members();
        }
        match self.main_file() {
            Some(main) if self.db.set_entry(&main).is_some() => {}
            _ => self.db.clear_entry(),
        }
        self.db.set_left_out(self.other_stories());
        self.settle_references();
    }

    fn settle_settings(&mut self) {
        let config = self.documents.get(&self.config_path());
        let text = config.and_then(|config| config.text()).map(str::to_owned);
        let mut settings = self.read_settings(text.as_deref());
        if text.is_none()
            && let Some(Found::Unreadable(reason)) = config.and_then(|config| config.saved.as_ref())
        {
            settings.error = Some(SettingsError::Config(Box::new(ConfigError::Io {
                path: self.shown_config_path().into(),
                source: std::io::Error::other(reason.clone()),
            })));
        }
        if matches!(settings.error, Some(SettingsError::Config(_))) {
            if self.valid_config.is_some() {
                let error = settings.error.take();
                settings = self.read_settings(self.valid_config.as_deref());
                settings.error = error;
            }
        } else {
            self.valid_config = text;
        }

        if *self.db.analysis_options() != settings.options {
            self.db.set_analysis_options(settings.options.clone());
        }
        let dialogue = self.chosen_dialogue.as_ref().or(settings.dialogue.as_ref());
        if self.db.dialect_config() != dialogue {
            self.db.set_dialect(dialogue.cloned());
        }
        self.settings = Arc::new(settings);
    }

    fn read_settings(&self, config: Option<&str>) -> Settings {
        let (key, shown) = (self.config_path(), self.shown_config_path());
        let file = config.map(|text| ConfigFile {
            key: &key,
            shown: &shown,
            text,
        });
        Settings::resolve(file, &self.overrides, &|path| {
            let document = self.documents.get(&normalize(path));
            if let Some(text) = document.and_then(|document| document.text()) {
                return Ok(text.to_owned());
            }
            Err(
                match document.and_then(|document| document.saved.as_ref()) {
                    Some(Found::Unreadable(reason)) => reason.clone(),
                    Some(Found::NotAllowed(how_to)) => {
                        format!("it's outside the project's folder. {how_to}")
                    }
                    _ => "there is no such file".to_owned(),
                },
            )
        })
    }

    /// Take in the new text of a file that stays in the project. Returns whether
    /// a different set of files could be in the project now.
    fn settle_text(&mut self, path: &str) -> bool {
        let id = self.db.file_id(path);
        let id = id.filter(|id| !self.db.is_library_file(*id));
        let text = self
            .documents
            .get(path)
            .and_then(|document| document.text());
        let (Some(id), Some(text)) = (id, text) else {
            return true;
        };
        let old = self.db.source(id).unwrap_or_default();
        if old == text {
            return false;
        }
        let was_good = !self.db.has_syntax_errors(id);
        let old = was_good.then(|| self.db.symbol_index());
        let text = text.to_owned();
        let included = self.db.include_paths(path).to_vec();
        self.db.set_file(path, text);
        if old.is_some()
            && let Some(document) = self.documents.get_mut(path)
        {
            Arc::make_mut(document).last_good = old;
        }
        *self.db.include_paths(path) != *included
    }

    /// Put the right files in the project.
    fn settle_members(&mut self) {
        let members = self.members();
        let old: Vec<String> = (self.db.file_ids())
            .filter(|id| !self.db.is_library_file(*id))
            .filter_map(|id| self.db.file_path(id).map(str::to_owned))
            .filter(|path| !members.contains(path))
            .collect();
        for path in old {
            self.db.remove_file(&path);
        }
        for path in members {
            let id = self.db.file_id(&path);
            let is_in = id.is_some_and(|id| !self.db.is_library_file(id));
            if !is_in && let Some(text) = self.text(&path).map(str::to_owned) {
                self.db.set_file(&path, text);
            }
        }
    }

    /// The `.brink` files that are stories by themselves, because there is no
    /// `brink.toml` that says they belong to this one.
    fn other_stories(&self) -> BTreeSet<FileId> {
        if self.settings.config.is_some() {
            return BTreeSet::new();
        }
        let files = self.db.file_ids();
        files
            .filter(|id| self.db.is_native(*id) && !self.db.is_library_file(*id))
            .filter(|id| Some(*id) != self.db.entry())
            .collect()
    }

    /// The files in the project: the story files in its folder, and whatever
    /// else they include.
    fn members(&mut self) -> BTreeSet<String> {
        let main = self.main_file();
        let belongs = |path: &str| {
            main.as_deref() == Some(path) || (is_source_file(path) && !self.root.is_outside(path))
        };
        let with_text = (self.documents.iter())
            .filter_map(|(path, document)| Some((path.clone(), document.text()?)));
        let (mut members, mut others) = (BTreeSet::new(), BTreeSet::new());
        for (path, text) in with_text {
            if belongs(&path) {
                members.insert(path.clone());
            } else if self.root.can_include(&path) {
                others.insert(path.clone());
            }
            if self.db.file_id(&path).is_none() {
                self.db.park_file(&path, text.to_owned());
            }
        }
        while !others.is_empty() {
            let included = self.included_by(&members, main.as_deref());
            let found: Vec<String> = others.intersection(&included).cloned().collect();
            if found.is_empty() {
                break;
            }
            for path in found {
                others.remove(&path);
                members.insert(path);
            }
        }
        members
    }

    /// The path of every file that `files` would include if they were the
    /// project.
    fn included_by(&self, files: &BTreeSet<String>, main: Option<&str>) -> BTreeSet<String> {
        let paths: Vec<&String> = files.iter().collect();
        let ids: BTreeMap<&str, FileId> = (paths.iter().zip(0..))
            .map(|(path, id)| (path.as_str(), FileId(id)))
            .collect();
        let path_of = |id: FileId| paths[id.0 as usize];
        let entry = main.and_then(|main| ids.get(main).copied());
        let all: Vec<FileId> = ids.values().copied().collect();
        let mains = main_files(&all, entry, |main| {
            let mut included = BTreeSet::new();
            let mut next = vec![main];
            while let Some(id) = next.pop() {
                for path in self.db.include_paths(path_of(id)) {
                    let target = resolve_include_path(path_of(main), path);
                    if let Some(&target) = ids.get(target.as_str())
                        && included.insert(target)
                    {
                        next.push(target);
                    }
                }
            }
            included
        });
        let mut included = BTreeSet::new();
        for (file, main) in mains {
            let paths = self.db.include_paths(path_of(file)).iter();
            included.extend(paths.map(|path| resolve_include_path(path_of(main), path)));
        }
        included
    }

    /// Work out which files the project has a use for, and forget the answers
    /// about others: nobody reports it when those change.
    fn settle_references(&mut self) {
        let mut referenced: BTreeSet<String> = [self.config_path()].into();
        referenced.extend(self.main_file());
        referenced.extend(self.settings.reads.iter().map(|path| normalize(path)));
        let included = self.db.included_files().keys();
        // `E201` has the `INCLUDE`s of a `.brink` file.
        let included = included
            .filter(|path| Language::of(path) != Language::Native && self.root.can_include(path));
        referenced.extend(included.cloned());
        referenced.extend(self.nearby_files());

        self.documents.retain(|path, document| {
            let exists = matches!(document.saved, Some(Found::Text(_) | Found::Unreadable(_)));
            let in_folder = !self.root.is_outside(path) && exists;
            in_folder
                || document.unsaved.is_some()
                || referenced.contains(path)
                || self.db.file_id(path).is_some()
        });
        self.referenced = referenced;
    }
}

fn normalize(path: &str) -> String {
    resolve_include_path(CONFIG_FILE_NAME, path)
}
