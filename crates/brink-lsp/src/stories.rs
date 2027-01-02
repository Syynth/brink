//! The stories in the folders that an editor has open.
//!
//! Each story is a [`LiveProject`], opened the way `brink compile` opens it, so
//! the two report the same errors. Names are only looked up within a story: two
//! that share a folder can both have a knot called `start`.
//!
//! Which stories there are:
//!
//! - one for every `brink.toml`. It has the main file that the `brink.toml`
//!   names, or else every `.brink` file in the folder;
//! - one for every other file that no story has: an `.ink` file that isn't
//!   included anywhere, or a `.brink` file without a `brink.toml`.
//!
//! A file can be in several stories. Each of them gets to know what happens to
//! it, and its problems are those of all of them together.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use brink_analyzer::AnalysisResult;
use brink_compiler::project::{ProjectFiles, ProjectFolder, has_native_files, open, open_folder};
use brink_db::{Change, Found, LintPolicy, LiveProject, ProjectDb, RuleSet};
use brink_environment::{SettingsError, resolve_include_path};
use brink_ide::fix::FixPolicy;
use brink_ir::{FileId, SymbolManifest};
use brink_project_config::{CONFIG_FILE_NAME, Dialect, find_config};
use brink_source_tree::{Language, Walk, is_ignored_dir};
use tower_lsp::lsp_types;

use crate::client::ClientSettings;
use crate::code_actions::workspace_edit;
use crate::convert::{self, LineIndex};

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum StoryId {
    /// The story of the `brink.toml` in this folder.
    Folder(PathBuf),
    /// The story that starts in this file.
    File(PathBuf),
}

pub struct Story {
    folder: ProjectFolder,
    live: LiveProject,
    /// What the files of the story depend on, as it was when it was opened. If
    /// that changes, the story is opened again.
    basis: Basis,
    /// The files that are in it.
    files: BTreeSet<PathBuf>,
    /// Those, and the other files that it has a use for, which may not exist.
    uses: BTreeSet<PathBuf>,
    /// The last finished check.
    analysis: Option<Arc<AnalysisResult>>,
    /// What that check found in each file.
    problems: BTreeMap<PathBuf, Vec<lsp_types::Diagnostic>>,
    is_checked: bool,
}

#[derive(Debug, PartialEq, Eq)]
struct Basis {
    main: Option<String>,
    has_config: bool,
    unpruned: Vec<String>,
}

impl Basis {
    fn of(live: &LiveProject) -> Self {
        let config = live.settings().config.as_ref();
        Self {
            main: live.main_file(),
            has_config: config.is_some(),
            unpruned: config.map_or_else(Vec::new, |config| config.unprune_dirs.clone()),
        }
    }
}

impl Story {
    fn open(id: &StoryId, client: &ClientSettings, buffers: &BTreeMap<PathBuf, String>) -> Self {
        let file = match id {
            StoryId::Folder(folder) => &folder.join(CONFIG_FILE_NAME),
            StoryId::File(file) => file,
        };
        let (folder, warnings) = ProjectFolder::of(file);
        for warning in warnings {
            tracing::warn!("{warning}");
        }
        let folder = folder
            .allow_includes(&client.allowed_includes)
            .explain_refusals(|folder| {
                format!("To use it, add `{folder}` to `allowInclude` in the settings of brink-lsp")
            });
        let live = match id {
            StoryId::Folder(_) => open_folder(&folder, &client.overrides),
            StoryId::File(file) => open(&folder, &folder.key(file), &client.overrides),
        };
        let live = live.unwrap_or_else(|error| {
            tracing::warn!("can't open {}: {error}", folder.root().display());
            LiveProject::new()
        });
        let mut story = Self {
            basis: Basis::of(&live),
            folder,
            live,
            files: BTreeSet::new(),
            uses: BTreeSet::new(),
            analysis: None,
            problems: BTreeMap::new(),
            is_checked: false,
        };
        story.note_files();
        let edits: Vec<Change> = buffers
            .iter()
            .filter_map(|(path, text)| {
                let path = story.key_to_tell(path)?;
                let text = text.clone();
                Some(Change::Edited { path, text })
            })
            .collect();
        story.take_in(edits, buffers);
        story
    }

    /// The key of a file, if the story should know what happens to it.
    fn key_to_tell(&self, path: &Path) -> Option<String> {
        let is_new_part = || {
            Language::of(path) == Language::Native
                && path.starts_with(self.folder.root())
                && has_native_files(&self.live)
                && config_folder(path).as_deref() == Some(self.folder.root())
                && !self.is_ignored(path)
        };
        if !self.uses.contains(path) && !is_new_part() {
            return None;
        }
        let key = self.folder.key(path);
        self.folder.refuse(&key).is_none().then_some(key)
    }

    /// Whether a file of the folder is in one that isn't looked through for
    /// source files, such as `target`.
    fn is_ignored(&self, path: &Path) -> bool {
        let unpruned = &self.basis.unpruned;
        let is_ignored = |name: &OsStr| {
            is_ignored_dir(name) && !unpruned.iter().any(|unpruned| name == unpruned.as_str())
        };
        let inside = path.strip_prefix(self.folder.root()).unwrap_or(path);
        inside.iter().any(is_ignored)
    }

    /// Returns whether the story has other files now.
    fn take_in(&mut self, changes: Vec<Change>, buffers: &BTreeMap<PathBuf, String>) -> bool {
        self.is_checked = false;
        self.live.apply(changes);
        loop {
            let needed: Vec<String> = self.live.needed_files().map(str::to_owned).collect();
            let mut changes: Vec<Change> = Vec::new();
            for path in needed {
                let can_read = self.folder.refuse(&path).is_none();
                let text = can_read.then(|| buffers.get(&self.folder.full_path(&path)));
                let found = self.folder.find(&path);
                changes.extend(text.flatten().cloned().map(|text| Change::Edited {
                    path: path.clone(),
                    text,
                }));
                changes.push(Change::OnDisk { path, found });
            }
            // Only when every file is there: one that comes in can use others.
            if changes.is_empty() {
                changes = self.forget_unused_files();
            }
            if changes.is_empty() {
                return self.note_files();
            }
            self.live.apply(changes);
        }
    }

    /// Changes that take out the `.ink` files that the main file doesn't include
    /// any more: they are other stories now.
    fn forget_unused_files(&self) -> Vec<Change> {
        let db = self.live.db();
        let Some(main) = db.entry().filter(|_| !has_native_files(&self.live)) else {
            return Vec::new();
        };
        let (mut used, mut mentioned) = (BTreeSet::new(), BTreeSet::new());
        let mut next = vec![main];
        while let Some(id) = next.pop() {
            if !used.insert(id) {
                continue;
            }
            let includes = db.hir(id).map_or(&[][..], |hir| &hir.includes);
            for include in includes {
                let path = db.resolve_include(id, &include.file_path);
                next.extend(path.and_then(|path| db.file_id(&path)));
                // The error for a missing file says if there is one next to this.
                // What that one includes doesn't count.
                let from = db.file_path(id).unwrap_or_default();
                mentioned.extend(db.file_id(&resolve_include_path(from, &include.file_path)));
            }
        }
        used.extend(mentioned);
        let unused = db
            .file_ids()
            .filter(|id| !used.contains(id) && !db.is_library_file(*id));
        unused
            .filter_map(|id| db.file_path(id))
            .flat_map(|path| {
                let path = path.to_owned();
                let found = Found::Missing;
                [
                    Change::Closed { path: path.clone() },
                    Change::OnDisk { path, found },
                ]
            })
            .collect()
    }

    fn note_files(&mut self) -> bool {
        let db = self.live.db();
        let ids = db.file_ids().filter(|id| !db.is_library_file(*id));
        let keys = ids.filter_map(|id| db.file_path(id));
        let files: BTreeSet<PathBuf> = keys.map(|key| self.folder.full_path(key)).collect();
        let others = self.live.referenced_files();
        let mut uses: BTreeSet<PathBuf> = others.map(|key| self.folder.full_path(key)).collect();
        uses.extend(files.iter().cloned());
        let is_different = files != self.files || uses != self.uses;
        (self.files, self.uses) = (files, uses);
        is_different
    }

    fn is_outdated(&self) -> bool {
        self.basis != Basis::of(&self.live)
    }

    fn check(&mut self, baselines: &BTreeMap<PathBuf, SymbolManifest>) {
        let db = self.live.db();
        self.analysis = Some(Arc::new(db.analysis().clone()));
        let mut problems = BTreeMap::new();
        for path in &self.files {
            let Some(file) = self.at(path) else {
                continue;
            };
            let found = self.live.diagnostics(&self.folder.key(path));
            let found = found
                .iter()
                .map(|problem| convert::problem_to_lsp(problem, &file.lines));
            let mut found: Vec<_> = found.collect();
            found.extend(file.rename_hints(baselines.get(path)));
            problems.insert(path.clone(), found);
        }
        let config = self.folder.full_path(CONFIG_FILE_NAME);
        problems.insert(config, self.settings_problems());
        self.problems = problems;
        self.is_checked = true;
    }

    fn settings_problems(&self) -> Vec<lsp_types::Diagnostic> {
        let settings = self.live.settings();
        let text = self.live.text(CONFIG_FILE_NAME);
        let mut problems = Vec::new();
        problems.extend(settings.error.as_ref().map(|error| match error {
            SettingsError::Config(error) => convert::config_error_to_lsp(error, text),
            SettingsError::HostManifest(error) => {
                convert::manifest_error_to_lsp(error, text.unwrap_or_default())
            }
            SettingsError::Mismatch(error) => {
                convert::config_problem_to_lsp(error.to_string(), brink_ir::Severity::Error)
            }
        }));
        if settings.config.is_some() {
            let warnings = settings.warnings.iter().map(|warning| &warning.message);
            let warnings = warnings.chain(&settings.dialogue_error);
            problems.extend(warnings.map(|message| {
                convert::config_problem_to_lsp(message.clone(), brink_ir::Severity::Warning)
            }));
        }
        problems
    }

    /// One of the story's files.
    fn at(&self, path: &Path) -> Option<StoryFile<'_>> {
        let db = self.live.db();
        let id = db.file_id(&self.folder.key(path))?;
        let source = db.source(id)?;
        let lines = LineIndex::new(source);
        Some(StoryFile {
            story: self,
            id,
            source,
            lines,
        })
    }

    /// The file to name the story after.
    fn main_path(&self) -> PathBuf {
        let main = self.live.main_file();
        self.folder
            .full_path(main.as_deref().unwrap_or(CONFIG_FILE_NAME))
    }

    /// Where a file is on disk. The standard library's files aren't.
    pub fn path(&self, id: FileId) -> Option<PathBuf> {
        let db = self.live.db();
        let key = db.file_path(id).filter(|_| !db.is_library_file(id))?;
        Some(self.folder.full_path(key))
    }

    pub fn url(&self, id: FileId) -> Option<lsp_types::Url> {
        lsp_types::Url::from_file_path(self.path(id)?).ok()
    }

    pub fn location(&self, id: FileId, range: rowan::TextRange) -> Option<lsp_types::Location> {
        let lines = LineIndex::new(self.db().source(id)?);
        Some(lsp_types::Location {
            uri: self.url(id)?,
            range: convert::to_lsp_range(range, &lines),
        })
    }

    pub fn db(&self) -> &ProjectDb {
        self.live.db()
    }

    /// The last finished check. The texts may have changed since.
    pub fn analysis(&self) -> &AnalysisResult {
        match &self.analysis {
            Some(analysis) => analysis,
            None => self.db().analysis(),
        }
    }

    pub fn live(&self) -> &LiveProject {
        &self.live
    }

    pub fn lints(&self) -> &LintPolicy {
        &self.live.settings().options.lints
    }

    pub fn fix_policy(&self) -> FixPolicy {
        let config = self.live.settings().config.as_ref();
        config.map_or_else(FixPolicy::new, |config| {
            FixPolicy::from_table(&config.fix, None)
        })
    }

    pub fn indent(&self) -> Option<u8> {
        self.live.settings().config.as_ref()?.indent
    }
}

/// A file that the client asks about, in the story to answer from.
pub struct StoryFile<'a> {
    pub story: &'a Story,
    pub id: FileId,
    pub source: &'a str,
    pub lines: LineIndex,
}

impl StoryFile<'_> {
    pub fn key(&self) -> &str {
        self.story.db().file_path(self.id).unwrap_or_default()
    }

    pub fn rules(&self) -> Option<RuleSet> {
        self.story.db().rules(self.id)
    }

    pub fn range(&self, range: rowan::TextRange) -> lsp_types::Range {
        convert::to_lsp_range(range, &self.lines)
    }

    pub fn offset(&self, position: lsp_types::Position) -> rowan::TextSize {
        convert::to_text_size(position, &self.lines)
    }

    /// Hints about names that look renamed by hand since the author opened or
    /// last saved the file (`docs/modules-spec.md` §5). Strict ink can't record
    /// a rename, so it gets none.
    fn rename_hints(&self, before: Option<&SymbolManifest>) -> Vec<lsp_types::Diagnostic> {
        let db = self.story.db();
        let is_native = db.is_native(self.id);
        let (Some(before), Some(now)) = (before, db.manifest(self.id)) else {
            return Vec::new();
        };
        if !is_native && db.analysis_options().dialect != Dialect::Brink {
            return Vec::new();
        }
        brink_ide::rename_detection::detect_undeclared_renames(before, now)
            .iter()
            .map(|hint| convert::rename_suspicion_to_lsp(hint, is_native, &self.lines))
            .collect()
    }
}

#[derive(Default)]
pub struct Stories {
    client: ClientSettings,
    /// The story files on disk, in the folders that are open.
    on_disk: BTreeSet<PathBuf>,
    /// The folders with a `brink.toml` that were found there, or above.
    configs: BTreeSet<PathBuf>,
    /// The text of every file that is open in the editor.
    buffers: BTreeMap<PathBuf, String>,
    /// What each of those declared when it was opened or last saved.
    baselines: BTreeMap<PathBuf, SymbolManifest>,
    by_id: BTreeMap<StoryId, Story>,
    /// Files whose problems may be different from what [`Self::check`] said last.
    stale: BTreeSet<PathBuf>,
}

impl Stories {
    /// Take in the files in the folders that are open in the editor.
    pub fn load(&mut self, client: ClientSettings) {
        for folder in &client.folders {
            self.configs.extend(config_in_or_above(folder));
            for entry in Walk::new(folder).flatten().filter(|entry| !entry.is_dir()) {
                let path = entry.into_path();
                if is_config(&path) {
                    self.configs.extend(path.parent().map(Path::to_path_buf));
                } else if is_story_file(&path) {
                    self.on_disk.insert(path);
                }
            }
        }
        self.client = client;
        self.by_id.clear();
        self.settle();
    }

    // ── What happens to files ────────────────────────────────────────

    /// The author opened a file.
    pub fn open(&mut self, path: &Path, text: &str) {
        self.buffers.insert(path.to_path_buf(), text.to_owned());
        self.tell(path, |_, path| {
            let text = text.to_owned();
            vec![Change::Edited { path, text }]
        });
        self.settle();
        self.remember_baseline(path);
    }

    /// The author typed. `text` is the whole file.
    pub fn edit(&mut self, path: &Path, text: &str) {
        self.buffers.insert(path.to_path_buf(), text.to_owned());
        let have_other_files = self.tell(path, |_, path| {
            let text = text.to_owned();
            vec![Change::Edited { path, text }]
        });
        if have_other_files {
            self.settle();
        }
    }

    /// The author saved a file. Some clients don't say with what text.
    pub fn save(&mut self, path: &Path, text: Option<String>) {
        if let Some(text) = text {
            self.buffers.insert(path.to_path_buf(), text.clone());
            self.tell(path, |_, path| {
                let text = text.clone();
                vec![Change::Saved { path, text }]
            });
        }
        self.changed_on_disk([path.to_path_buf()]);
        self.remember_baseline(path);
    }

    /// The author closed a file, which goes back to what is on disk.
    pub fn close(&mut self, path: &Path) {
        self.buffers.remove(path);
        self.baselines.remove(path);
        self.tell(path, |_, path| vec![Change::Closed { path }]);
        self.changed_on_disk([path.to_path_buf()]);
    }

    /// Something else created, changed or deleted these files or folders.
    pub fn changed_on_disk(&mut self, paths: impl IntoIterator<Item = PathBuf>) {
        for path in paths {
            let in_folder: Vec<PathBuf> = (self.on_disk.range(path.clone()..))
                .take_while(|file| file.starts_with(&path) && **file != path)
                .cloned()
                .collect();
            for file in in_folder {
                self.file_changed_on_disk(&file);
            }
            self.file_changed_on_disk(&path);
        }
        self.settle();
    }

    fn file_changed_on_disk(&mut self, path: &Path) {
        let is_there = path.is_file();
        if is_config(path)
            && let Some(folder) = path.parent()
        {
            if is_there && !self.is_ignored(path) {
                self.configs.insert(folder.to_path_buf());
            } else if !is_there {
                self.configs.remove(folder);
            }
        } else if !is_there {
            self.on_disk.remove(path);
        } else if is_story_file(path) && self.is_in_open_folder(path) && !self.is_ignored(path) {
            self.on_disk.insert(path.to_path_buf());
        }
        // While a file is open, its text is the editor's, even if that is the
        // same as what was on disk before.
        let text = self.buffers.get(path).cloned();
        self.tell(path, |folder, path| {
            let found = folder.find(&path);
            let edited = text.clone().map(|text| Change::Edited {
                path: path.clone(),
                text,
            });
            let on_disk = Change::OnDisk { path, found };
            std::iter::once(on_disk).chain(edited).collect()
        });
    }

    /// Read every `brink.toml` again.
    pub fn reload_settings(&mut self) {
        let configs = self
            .configs
            .iter()
            .map(|folder| folder.join(CONFIG_FILE_NAME));
        let configs: Vec<PathBuf> = configs.collect();
        self.changed_on_disk(configs);
    }

    /// Tell every story that has a use for a file. Returns whether any of them
    /// has other files now.
    fn tell(
        &mut self,
        path: &Path,
        changes: impl Fn(&ProjectFolder, String) -> Vec<Change>,
    ) -> bool {
        let mut have_other_files = false;
        for story in self.by_id.values_mut() {
            let Some(key) = story.key_to_tell(path) else {
                continue;
            };
            let before = story.files.clone();
            let changes = changes(&story.folder, key);
            if story.take_in(changes, &self.buffers) || story.is_outdated() {
                have_other_files = true;
                self.stale.extend(before);
            }
        }
        have_other_files
    }

    fn remember_baseline(&mut self, path: &Path) {
        let manifest = self
            .file(path)
            .and_then(|file| file.story.db().manifest(file.id).cloned());
        if let Some(manifest) = manifest {
            self.baselines.insert(path.to_path_buf(), manifest);
            for story in self.by_id.values_mut() {
                if story.files.contains(path) {
                    story.is_checked = false;
                }
            }
        }
    }

    fn is_in_open_folder(&self, path: &Path) -> bool {
        let folders = &self.client.folders;
        folders.iter().any(|folder| path.starts_with(folder))
    }

    /// Whether a file is in a folder that isn't looked through, such as
    /// `node_modules`. The path to the folder that the author opened doesn't
    /// count.
    fn is_ignored(&self, path: &Path) -> bool {
        let folders = self.client.folders.iter();
        let inside = folders.filter_map(|folder| path.strip_prefix(folder).ok());
        let inside = inside.min_by_key(|path| path.components().count());
        inside.is_some_and(|path| path.iter().any(is_ignored_dir))
    }

    // ── Which stories there are ──────────────────────────────────────

    /// The story files there are: on disk or only in the editor.
    fn story_files(&self) -> BTreeSet<PathBuf> {
        let open = self.buffers.keys().filter(|path| is_story_file(path));
        self.on_disk.iter().chain(open).cloned().collect()
    }

    /// Open the stories that aren't, and close the ones that are gone.
    fn settle(&mut self) {
        let files = self.story_files();
        let mut owners = Owners::default();
        let mut configs = self.configs.clone();
        configs.extend(files.iter().filter_map(|file| owners.of(file)));

        let is_right = |id: &StoryId, story: &Story, owners: &mut Owners| {
            !story.is_outdated()
                && match id {
                    StoryId::Folder(folder) => configs.contains(folder),
                    StoryId::File(file) => {
                        let root = owners.of(file);
                        let root = root.as_deref().or(file.parent());
                        files.contains(file) && root == Some(story.folder.root())
                    }
                }
        };
        let mut gone = Vec::new();
        for (id, story) in &self.by_id {
            if !is_right(id, story, &mut owners) {
                gone.push(id.clone());
            }
        }
        for id in gone {
            self.close_story(&id);
        }

        for folder in configs {
            self.open_story(StoryId::Folder(folder));
        }
        let mut covered: BTreeSet<PathBuf> = (self.by_id.values())
            .flat_map(|story| story.files.iter().cloned())
            .collect();
        for file in files {
            if !covered.contains(&file) {
                covered.extend(self.open_story(StoryId::File(file)).files.iter().cloned());
            }
        }
        for id in self.parts_of_other_stories() {
            self.close_story(&id);
        }
    }

    fn open_story(&mut self, id: StoryId) -> &Story {
        self.by_id.entry(id).or_insert_with_key(|id| {
            let story = Story::open(id, &self.client, &self.buffers);
            self.stale.extend(story.files.iter().cloned());
            story
        })
    }

    fn close_story(&mut self, id: &StoryId) {
        if let Some(story) = self.by_id.remove(id) {
            self.stale.extend(story.problems.into_keys());
            self.stale.extend(story.files);
        }
    }

    /// The stories whose main file is included by another one. Of files that
    /// include each other, the first is the main one.
    fn parts_of_other_stories(&self) -> Vec<StoryId> {
        let mut stories_with: BTreeMap<&Path, Vec<&StoryId>> = BTreeMap::new();
        for (id, story) in &self.by_id {
            for file in &story.files {
                stories_with.entry(file).or_default().push(id);
            }
        }
        let is_part = |id: &StoryId, story: &Story| {
            let StoryId::File(main) = id else {
                return false;
            };
            let with_main = stories_with.get(main.as_path()).into_iter().flatten();
            with_main
                .filter(|other| **other != id)
                .any(|other| match other {
                    StoryId::Folder(_) => true,
                    StoryId::File(other) => other < main || !story.files.contains(other),
                })
        };
        let parts = self.by_id.iter().filter(|(id, story)| is_part(id, story));
        parts.map(|(id, _)| id.clone()).collect()
    }

    // ── Answers ──────────────────────────────────────────────────────

    /// A file, in every story that has it. The one to answer from if one is
    /// enough is first: that of the nearest folder.
    pub fn in_stories(&self, path: &Path) -> Vec<StoryFile<'_>> {
        let stories = self.by_id.values();
        let mut files: Vec<_> = stories.filter_map(|story| story.at(path)).collect();
        files.sort_by_key(|file| {
            let root = file.story.folder.root();
            let is_inside = path.starts_with(root);
            Reverse(is_inside.then(|| root.components().count()))
        });
        files
    }

    /// A file, in the story to answer questions about it from.
    pub fn file(&self, path: &Path) -> Option<StoryFile<'_>> {
        self.in_stories(path).into_iter().next()
    }

    /// Every place that uses what is at a place in a file.
    pub fn references(
        &self,
        path: &Path,
        position: lsp_types::Position,
        with_declaration: bool,
    ) -> Vec<lsp_types::Location> {
        let mut places = Vec::new();
        for file in self.in_stories(path) {
            let found = brink_ide::navigation::find_references(
                file.story.db(),
                file.story.analysis(),
                file.id,
                file.offset(position),
                with_declaration,
            );
            for place in found {
                let place = file.story.location(place.file, place.range);
                places.extend(place.filter(|place| !places.contains(place)));
            }
        }
        places
    }

    /// The edits that rename what is at a place in a file, in every story that
    /// has the file. `None` if they can't all be made.
    pub fn rename(
        &self,
        path: &Path,
        position: lsp_types::Position,
        new_name: &str,
    ) -> Option<lsp_types::WorkspaceEdit> {
        let mut all: HashMap<lsp_types::Url, Vec<lsp_types::TextEdit>> = HashMap::new();
        for file in self.in_stories(path) {
            let (db, analysis) = (file.story.db(), file.story.analysis());
            let offset = file.offset(position);
            let renamed = brink_ide::rename::rename(db, analysis, file.id, offset, new_name);
            let Some(renamed) = renamed else {
                continue;
            };
            let edit = workspace_edit(file.story, &renamed.edits)?;
            for (url, edits) in edit.changes.into_iter().flatten() {
                let known = all.entry(url).or_default();
                for edit in edits {
                    if !known.contains(&edit) {
                        known.push(edit);
                    }
                }
            }
        }
        (!all.is_empty()).then(|| lsp_types::WorkspaceEdit {
            changes: Some(all),
            ..lsp_types::WorkspaceEdit::default()
        })
    }

    pub fn takes_relative_patterns(&self) -> bool {
        self.client.takes_relative_patterns
    }

    pub fn file_count(&self) -> usize {
        let files = self.by_id.values().flat_map(|story| &story.files);
        files.collect::<BTreeSet<_>>().len()
    }

    pub fn stories(&self) -> impl Iterator<Item = &Story> {
        self.by_id.values()
    }

    /// The keys of the `.ink` files that a story could include.
    pub fn includable_files(&self, story: &Story) -> Vec<String> {
        let root = story.folder.root();
        let config = config_in(root);
        let mut owners = Owners::default();
        self.story_files()
            .iter()
            .filter(|file| file.starts_with(root) && Language::of(file) == Language::Ink)
            .filter(|file| owners.of(file) == config)
            .map(|file| story.folder.key(file))
            .collect()
    }

    /// Files to watch that aren't story files in an open folder.
    pub fn other_files_to_watch(&self) -> BTreeSet<PathBuf> {
        let uses = self.by_id.values().flat_map(|story| &story.uses);
        uses.filter(|path| {
            !(self.is_in_open_folder(path) && (is_config(path) || is_story_file(path)))
        })
        .cloned()
        .collect()
    }

    /// Check the stories that changed. Returns the problems of every file whose
    /// problems may be different now.
    pub fn check(&mut self) -> BTreeMap<PathBuf, Vec<lsp_types::Diagnostic>> {
        for story in self.by_id.values_mut().filter(|story| !story.is_checked) {
            self.stale
                .extend(std::mem::take(&mut story.problems).into_keys());
            story.check(&self.baselines);
            self.stale.extend(story.problems.keys().cloned());
        }
        let stale = std::mem::take(&mut self.stale).into_iter();
        stale
            .map(|path| {
                let problems = self.problems(&path);
                (path, problems)
            })
            .collect()
    }

    /// What is wrong with a file in any of its stories. A problem that only some
    /// of them have names those.
    fn problems(&self, path: &Path) -> Vec<lsp_types::Diagnostic> {
        let mut stories = 0;
        let mut all: Vec<(&lsp_types::Diagnostic, Vec<&Story>)> = Vec::new();
        for story in self.by_id.values() {
            let Some(problems) = story.problems.get(path) else {
                continue;
            };
            stories += 1;
            for problem in problems {
                match all.iter_mut().find(|(other, _)| *other == problem) {
                    None => all.push((problem, vec![story])),
                    Some((_, with_it)) => {
                        if !with_it.iter().any(|other| std::ptr::eq(*other, story)) {
                            with_it.push(story);
                        }
                    }
                }
            }
        }
        let named = all.into_iter().map(|(problem, with_it)| {
            let mut problem = problem.clone();
            if with_it.len() < stories {
                let names = with_it
                    .iter()
                    .filter_map(|story| in_project(&story.main_path()));
                problem.related_information = Some(names.collect());
            }
            problem
        });
        named.collect()
    }
}

pub fn lock(stories: &Mutex<Stories>) -> MutexGuard<'_, Stories> {
    stories.lock().unwrap_or_else(PoisonError::into_inner)
}

fn in_project(main: &Path) -> Option<lsp_types::DiagnosticRelatedInformation> {
    Some(lsp_types::DiagnosticRelatedInformation {
        location: lsp_types::Location {
            uri: lsp_types::Url::from_file_path(main).ok()?,
            range: lsp_types::Range::default(),
        },
        message: format!("in project: {}", main.display()),
    })
}

/// The folder of the `brink.toml` that each file belongs to, looked up once for
/// each folder.
#[derive(Default)]
struct Owners(BTreeMap<PathBuf, Option<PathBuf>>);

impl Owners {
    fn of(&mut self, file: &Path) -> Option<PathBuf> {
        let folder = file.parent()?;
        if let Some(owner) = self.0.get(folder) {
            return owner.clone();
        }
        let owner = config_in_or_above(folder);
        self.0.insert(folder.to_path_buf(), owner.clone());
        owner
    }
}

/// The folder of the `brink.toml` that a file belongs to.
fn config_folder(file: &Path) -> Option<PathBuf> {
    config_in_or_above(file.parent()?)
}

fn config_in_or_above(folder: &Path) -> Option<PathBuf> {
    find_config(folder)?.parent().map(Path::to_path_buf)
}

fn config_in(folder: &Path) -> Option<PathBuf> {
    config_in_or_above(folder).filter(|found| found == folder)
}

fn is_config(path: &Path) -> bool {
    path.file_name()
        .is_some_and(|name| name == CONFIG_FILE_NAME)
}

fn is_story_file(path: &Path) -> bool {
    Language::from_extension(path).is_some()
}

#[cfg(test)]
mod tests;
