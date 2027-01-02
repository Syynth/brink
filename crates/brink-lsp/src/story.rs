//! Questions about one story, and the check of it.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use brink_compiler::project::ProjectFolder;
use brink_db::{LintPolicy, LiveProject, ProjectDb, RuleSet};
use brink_environment::SettingsError;
use brink_ide::fix::FixPolicy;
use brink_ir::{FileId, SymbolManifest};
use brink_project_config::{CONFIG_FILE_NAME, Dialect};
use tower_lsp::lsp_types;

use crate::convert::{self, LineIndex};

/// A story as it was at one moment, to ask about while the author types on. A
/// [`brink_db::Snapshot`] in its folder.
pub struct Snapshot {
    pub folder: Arc<ProjectFolder>,
    pub live: brink_db::Snapshot,
}

impl Snapshot {
    /// Ask something. `None` if the story changed before there was an answer. An
    /// edit waits for the question to stop, so it can't wait for the stories'
    /// lock, which the edit has.
    pub fn ask<T>(self, question: impl FnOnce(Story<'_>) -> T) -> Option<T> {
        let Self { folder, live } = self;
        live.ask(|live| {
            question(Story {
                folder: &folder,
                live,
            })
        })
    }
}

/// An open story, to read.
#[derive(Clone, Copy)]
pub struct Story<'a> {
    pub folder: &'a ProjectFolder,
    pub live: &'a LiveProject,
}

impl<'a> Story<'a> {
    pub fn db(self) -> &'a ProjectDb {
        self.live.db()
    }

    /// The files that are in it.
    pub fn files(self) -> BTreeSet<PathBuf> {
        let db = self.db();
        let ids = db.file_ids().filter(|id| !db.is_library_file(*id));
        let keys = ids.filter_map(|id| db.file_path(id));
        keys.map(|key| self.folder.full_path(key)).collect()
    }

    /// One of the story's files.
    pub fn at(self, path: &Path) -> Option<StoryFile<'a>> {
        let db = self.db();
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
    pub fn main_path(self) -> PathBuf {
        let main = self.live.main_file();
        self.folder
            .full_path(main.as_deref().unwrap_or(CONFIG_FILE_NAME))
    }

    /// Where a file is on disk. The standard library's files aren't.
    pub fn path(self, id: FileId) -> Option<PathBuf> {
        let db = self.db();
        let key = db.file_path(id).filter(|_| !db.is_library_file(id))?;
        Some(self.folder.full_path(key))
    }

    pub fn url(self, id: FileId) -> Option<lsp_types::Url> {
        lsp_types::Url::from_file_path(self.path(id)?).ok()
    }

    pub fn location(self, id: FileId, range: rowan::TextRange) -> Option<lsp_types::Location> {
        let lines = LineIndex::new(self.db().source(id)?);
        Some(lsp_types::Location {
            uri: self.url(id)?,
            range: convert::to_lsp_range(range, &lines),
        })
    }

    pub fn lints(self) -> &'a LintPolicy {
        &self.live.settings().options.lints
    }

    pub fn fix_policy(self) -> FixPolicy {
        let config = self.live.settings().config.as_ref();
        config.map_or_else(FixPolicy::new, |config| {
            FixPolicy::from_table(&config.fix, None)
        })
    }

    pub fn indent(self) -> Option<u8> {
        self.live.settings().config.as_ref()?.indent
    }

    /// Everything that is wrong, for each file. `baselines` is what open files
    /// declared when they were opened or last saved.
    pub fn problems(
        self,
        baselines: &BTreeMap<PathBuf, Arc<SymbolManifest>>,
    ) -> BTreeMap<PathBuf, Vec<lsp_types::Diagnostic>> {
        let mut problems = BTreeMap::new();
        for path in self.files() {
            let Some(file) = self.at(&path) else {
                continue;
            };
            let found = self.live.diagnostics(file.key());
            let found = found
                .iter()
                .map(|problem| convert::problem_to_lsp(problem, &file.lines));
            let mut found: Vec<_> = found.collect();
            found.extend(file.rename_hints(baselines.get(&path).map(Arc::as_ref)));
            problems.insert(path, found);
        }
        let config = self.folder.full_path(CONFIG_FILE_NAME);
        problems.insert(config, self.settings_problems());
        problems
    }

    fn settings_problems(self) -> Vec<lsp_types::Diagnostic> {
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
}

/// A file that the client asks about, in the story to answer from.
pub struct StoryFile<'a> {
    pub story: Story<'a>,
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
