//! `brink.toml` applied to a session.
//!
//! Applying a project config is not a wasm concern: every consumer opens a
//! project, discovers a `brink.toml`, and has to resolve the same
//! precedence from it. Keeping the application in the wasm wrapper meant a
//! native host had to re-derive it — which the GPUI spike did, and got a
//! thinner version of (see the decision log, "Both studio consumers sit on
//! the same layer").
//!
//! What stays with the host is the part that is genuinely theirs:
//! **discovery** (which file, read how) and the **CLI/API override tier**
//! that outranks the file (`set_lint_overrides` and friends). This module
//! owns the middle: given a parsed config, resolve it onto the session.

use std::collections::BTreeMap;

use brink_environment::{AnalysisOptions, OptionOverrides, Settings};
use brink_project_config::{FixPolicy, ProjectConfig, ProseDialect};

use crate::session::IdeSession;

/// The settings a `brink.toml` resolved to, as a consumer reads them back.
///
/// Every field is **wholesale-replaced** on each application: a key removed
/// from the file between two calls must stop applying rather than stay stuck
/// at a stale value.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ProjectSettings {
    /// `[project] entry` (#2331) — the file compilation starts from.
    pub entry: Option<String>,
    /// `[project] indent` (#3149).
    pub indent: Option<u8>,
    /// `[prose] dialect` (#3211).
    pub prose_dialect: Option<ProseDialect>,
    /// `[prose] enable` (#3211).
    pub prose_enable: Option<bool>,
    /// `[prose] dictionary` (#3211).
    pub prose_dictionary: Vec<String>,
    /// `[fix]` per-code policy (#3419/#3420).
    pub fix: BTreeMap<String, FixPolicy>,
    /// The resolved `[dialogue]` dialect (#3387), or `None` when the file
    /// declares none — in which case nothing is registered, deliberately.
    pub dialogue: Option<brink_ir::DialogueDialect>,
    /// Why `[dialogue]` failed to resolve, if it did. Loud, never silent:
    /// the previous dialect is dropped rather than left stale under a config
    /// the author is actively editing.
    pub dialogue_error: Option<String>,
    /// Why the manifest `[host] manifest` names could not be loaded, if it
    /// could not (#3671). The session carries on without one.
    pub host_manifest_error: Option<String>,
    /// Every file this config reads — `[dialogue]`'s file, the host
    /// manifest — as session keys. A host loads these into the session if
    /// it does not hold them, and applies the config again when one changes
    /// (decision log 2026-10-09, #3671).
    pub config_reads: Vec<String>,
    /// `[cast]` (decision log 2026-10-10): the Player's per-speaker colours.
    pub cast: Vec<brink_project_config::CastMember>,
}

impl IdeSession {
    /// Use the settings of a parsed `brink.toml`, returning its warnings.
    ///
    /// Everything starts over from the defaults, so a setting that is no longer
    /// in the file stops applying (#3939). What the host set itself, through
    /// `set_language_dialect` and the like, still wins over the file (#1005).
    ///
    /// `config_dir` is the directory `brink.toml` is in: the paths in it are
    /// relative to that.
    pub fn apply_project_config(
        &mut self,
        config: &ProjectConfig,
        config_dir: Option<&str>,
    ) -> Vec<String> {
        self.apply_project_config_with_reader(config, config_dir, &|_| None)
    }

    /// [`Self::apply_project_config`] with a second place to find the files
    /// `brink.toml` names: `read_file` is asked for one the session doesn't
    /// have. A host whose session holds only story sources — the native
    /// studio's analysis worker — serves them from the project directory
    /// through it; the web studio's session holds every file and passes
    /// nothing.
    pub fn apply_project_config_with_reader(
        &mut self,
        config: &ProjectConfig,
        config_dir: Option<&str>,
        read_file: &dyn Fn(&str) -> Option<String>,
    ) -> Vec<String> {
        self.settings = ProjectSettings {
            entry: config.entry.clone(),
            indent: config.indent,
            prose_dialect: config.prose_dialect,
            prose_enable: config.prose_enable,
            prose_dictionary: config.prose_dictionary.clone(),
            fix: config.fix.clone(),
            cast: config.cast.clone(),
            ..ProjectSettings::default()
        };
        self.set_draft_globs(config.drafts.clone());

        let mut warnings: Vec<String> = Vec::new();
        self.apply_dialogue_config(config, config_dir, read_file, &mut warnings);

        let config_key = match config_dir {
            Some("") | None => brink_project_config::CONFIG_FILE_NAME.to_owned(),
            Some(dir) => format!("{dir}/{}", brink_project_config::CONFIG_FILE_NAME),
        };
        // The host's own settings go on top afterwards, so the manifest is
        // loaded and checked even while a registered one is used instead.
        let settings = Settings::from_config(
            config.clone(),
            &config_key,
            &OptionOverrides::default(),
            &|key| self.read_for_config(key, read_file),
        );
        warnings.extend(settings.warnings.into_iter().map(|w| w.message));
        self.settings.config_reads.extend(settings.host_manifest);
        if let Some(error) = settings.error {
            // A session goes on without a manifest it can't load.
            let message = error.to_string();
            warnings.push(message.clone());
            self.settings.host_manifest_error = Some(message);
        }
        warnings.extend(self.set_file_options(settings.options));
        warnings
    }

    /// A file `brink.toml` names, from the session or else `read_file`.
    fn read_for_config(
        &self,
        key: &str,
        read_file: &dyn Fn(&str) -> Option<String>,
    ) -> Result<String, String> {
        let db = self.db();
        db.file_ids()
            .find(|&id| db.file_path(id) == Some(key))
            .and_then(|id| db.source(id).map(str::to_owned))
            .or_else(|| read_file(key))
            .ok_or_else(|| {
                if key.starts_with("../") || key == ".." || std::path::Path::new(key).is_absolute()
                {
                    "it is outside the project folder, which the studio does not read; \
                     open the folder that holds both"
                        .to_owned()
                } else {
                    "it is not in the project".to_owned()
                }
            })
    }

    /// `[dialogue]` (#3387, RULED): resolve and register — or, absent,
    /// register NOTHING. "The project file wins": a mount-time embedder
    /// option only ever fills in for a project that declares nothing.
    fn apply_dialogue_config(
        &mut self,
        config: &ProjectConfig,
        config_dir: Option<&str>,
        extra: &dyn Fn(&str) -> Option<String>,
        warnings: &mut Vec<String>,
    ) {
        let Some(dialogue) = config.dialogue.as_ref() else {
            self.clear_dialect();
            return;
        };
        let candidates = |path: &str| match config_dir {
            Some("") | None => vec![path.to_owned()],
            Some(dir) => vec![format!("{dir}/{path}"), path.to_owned()],
        };
        if let Some(file) = dialogue.file.as_deref() {
            self.settings.config_reads = candidates(file);
        }
        let read_file = |path: &str| {
            candidates(path)
                .iter()
                .find_map(|key| self.read_for_config(key, extra).ok())
        };
        match crate::dialect_config::resolve_dialogue_config(dialogue, &read_file) {
            Ok(dialect) => {
                self.set_dialect_config(dialect.clone());
                self.settings.dialogue = Some(dialect);
            }
            Err(message) => {
                warnings.push(format!("[dialogue]: {message}"));
                self.clear_dialect();
                self.settings.dialogue_error = Some(message);
            }
        }
    }

    /// Forget everything `brink.toml` had set, for a host whose file is gone
    /// (#2332). What the host set itself stays.
    pub fn clear_project_config(&mut self) {
        self.settings = ProjectSettings::default();
        self.set_draft_globs(Vec::new());
        self.clear_dialect();
        self.set_file_options(AnalysisOptions::default());
    }

    /// The settings the last applied `brink.toml` resolved to.
    #[must_use]
    pub fn project_settings(&self) -> &ProjectSettings {
        &self.settings
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NAMES_MANIFEST: &str = "[host]\nmanifest = \"build/host.json\"\n";

    fn manifest(type_name: &str) -> String {
        format!(r#"{{ "types": [{{ "name": "{type_name}", "base": "string" }}] }}"#)
    }

    fn apply(session: &mut IdeSession, toml: &str) -> Vec<String> {
        let (config, _) = brink_project_config::parse_str(toml).expect("valid brink.toml");
        session.apply_project_config(&config, Some(""))
    }

    fn manifest_type(session: &IdeSession) -> Option<String> {
        session
            .analysis_options()
            .host_manifest
            .map(|m| m.types[0].name.clone())
    }

    #[test]
    fn the_manifest_brink_toml_names_is_loaded_from_the_session() {
        let mut session = IdeSession::new();
        session.update_source("build/host.json", manifest("FromFile"));
        let warnings = apply(&mut session, NAMES_MANIFEST);
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(manifest_type(&session).as_deref(), Some("FromFile"));
        assert_eq!(
            session.project_settings().config_reads,
            vec!["build/host.json".to_owned()],
            "what a host watches"
        );
        assert_eq!(session.project_settings().host_manifest_error, None);
    }

    #[test]
    fn a_registered_manifest_wins_and_survives_the_config() {
        let mut session = IdeSession::new();
        session.update_source("build/host.json", manifest("FromFile"));
        session.set_host_manifest(
            serde_json::from_str(&manifest("Registered")).expect("valid manifest"),
        );
        apply(&mut session, NAMES_MANIFEST);
        assert_eq!(manifest_type(&session).as_deref(), Some("Registered"));

        // Clearing the config drops the file's, never the registered one.
        session.clear_project_config();
        assert_eq!(manifest_type(&session).as_deref(), Some("Registered"));

        // And with the registered one gone, the file's applies again.
        apply(&mut session, NAMES_MANIFEST);
        session.clear_host_manifest();
        assert_eq!(manifest_type(&session).as_deref(), Some("FromFile"));
    }

    #[test]
    fn a_missing_manifest_is_a_warning_and_analysis_goes_on_without_one() {
        let mut session = IdeSession::new();
        session.update_source("build/host.json", manifest("FromFile"));
        apply(&mut session, NAMES_MANIFEST);
        session.remove_file("build/host.json");
        let warnings = apply(&mut session, NAMES_MANIFEST);
        assert_eq!(manifest_type(&session), None, "the old one is not kept");
        assert!(
            warnings.iter().any(|w| w.contains("build/host.json")),
            "{warnings:?}"
        );
        let error = session.project_settings().host_manifest_error.clone();
        assert!(
            error
                .as_deref()
                .is_some_and(|e| e.contains("not in the project")),
            "{error:?}"
        );
        assert_eq!(
            session.project_settings().config_reads,
            vec!["build/host.json".to_owned()],
            "still watched, so it is picked up when it appears"
        );
    }

    #[test]
    fn a_manifest_outside_the_folder_says_so() {
        let mut session = IdeSession::new();
        apply(&mut session, "[host]\nmanifest = \"../build/host.json\"\n");
        let error = session.project_settings().host_manifest_error.clone();
        assert!(
            error
                .as_deref()
                .is_some_and(|e| e.contains("outside the project folder")),
            "{error:?}"
        );
    }

    #[test]
    fn the_config_reads_follow_the_config() {
        let mut session = IdeSession::new();
        apply(
            &mut session,
            "[dialogue]\nfile = \"dialect.json\"\n[host]\nmanifest = \"build/host.json\"\n",
        );
        assert_eq!(
            session.project_settings().config_reads,
            vec!["dialect.json".to_owned(), "build/host.json".to_owned()]
        );
        // A config that names nothing reads nothing — not what the last one read.
        apply(&mut session, "[project]\ndialect = \"brink\"\n");
        assert_eq!(
            session.project_settings().config_reads,
            Vec::<String>::new()
        );
    }

    const BRINK: &str = "[project]\ndialect = \"brink\"\ntypes = \"gradual\"\n\n\
                         [lints]\nE014 = \"deny\"\n";

    #[test]
    fn a_setting_removed_from_the_file_goes_back_to_its_default() {
        let mut session = IdeSession::new();
        apply(&mut session, BRINK);
        assert_eq!(session.language_dialect(), brink_db::Dialect::Brink);

        apply(&mut session, "[project]\nentry = \"main.ink\"\n");
        let mut fresh = IdeSession::new();
        apply(&mut fresh, "[project]\nentry = \"main.ink\"\n");
        assert_eq!(session.analysis_options(), fresh.analysis_options());
    }

    #[test]
    fn every_setting_goes_back_to_its_default_when_the_file_is_gone() {
        let mut session = IdeSession::new();
        session.update_source("build/host.json", manifest("FromFile"));
        apply(&mut session, &format!("{BRINK}\n{NAMES_MANIFEST}"));
        session.clear_project_config();
        assert_eq!(
            session.analysis_options(),
            IdeSession::new().analysis_options()
        );
    }

    #[test]
    fn what_the_host_set_itself_wins_over_the_file_in_either_order() {
        for host_first in [true, false] {
            let mut session = IdeSession::new();
            if !host_first {
                apply(&mut session, BRINK);
            }
            session.set_language_dialect(brink_db::Dialect::StrictInk);
            session.set_lint_overrides(
                [("E014".to_owned(), brink_project_config::LintLevel::Allow)].into(),
            );
            if host_first {
                apply(&mut session, BRINK);
            }
            let options = session.analysis_options();
            assert_eq!(options.dialect, brink_db::Dialect::StrictInk);
            assert_eq!(options.types, Some(brink_db::TypePolicy::Gradual));
            assert_eq!(
                options.lints.overrides.get("E014"),
                Some(&brink_project_config::LintLevel::Allow)
            );
            session.clear_project_config();
            assert_eq!(session.language_dialect(), brink_db::Dialect::StrictInk);
        }
    }
}
