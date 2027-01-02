//! Working out a project's settings from its `brink.toml` and what the
//! program was told by its own flags.
//!
//! Every program does it with [`Settings`]: `brink compile`, `brink ide`, the
//! language server, Bevy and the studios. They differ only in where they get
//! the text from and in what they do about an error.

use std::fmt;

use brink_ir::DialogueDialect;
use brink_project_config::{ConfigError, Dialect, DialogueConfig, ProjectConfig, TypePolicy};

use crate::{
    AnalysisOptions, HostManifestError, ManifestSource, OptionOverrides, load_host_manifest,
    resolve_config_path, resolve_dialogue_config,
};

/// A `brink.toml` a program found and read.
#[derive(Debug, Clone, Copy)]
pub struct ConfigFile<'a> {
    /// The path as the program's `read` names files, with `/` separators. The
    /// paths in the file are relative to its folder.
    pub key: &'a str,
    /// The path to show people, which may be longer than `key`.
    pub shown: &'a str,
    pub text: &'a str,
}

/// A project's settings.
#[derive(Debug, Default)]
pub struct Settings {
    pub options: AnalysisOptions,
    /// What `brink.toml` says, for the settings that [`AnalysisOptions`]
    /// doesn't have. `None` when there isn't one or it can't be read as one.
    pub config: Option<ProjectConfig>,
    /// The path of the manifest `[host] manifest` names, whether or not it
    /// could be loaded.
    pub host_manifest: Option<String>,
    /// Why that one couldn't be loaded, if the program goes on without it
    /// ([`ManifestSource::FromConfigIfLoadable`]).
    pub host_manifest_error: Option<HostManifestError>,
    /// The dialogue conventions `[dialogue]` declares.
    pub dialogue: Option<DialogueDialect>,
    /// Why there are none although `[dialogue]` declares some. A compile
    /// doesn't use them, so this doesn't stop one.
    pub dialogue_error: Option<String>,
    /// Every file `brink.toml` names, whether or not it could be read. When one
    /// changes, the settings can.
    pub reads: Vec<String>,
    /// Things to tell the author that don't stop the project from being used.
    pub warnings: Vec<SettingsWarning>,
    /// What is wrong with the settings, if something is. The rest of the
    /// settings are still filled in, so that an editor can carry on; a compile
    /// has to stop.
    pub error: Option<SettingsError>,
}

/// Something in a project's settings that has no effect, or not the one its
/// author may have meant.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SettingsWarning {
    /// The `brink.toml` it's about. `None` when it's about a flag, or when the
    /// message names the file it's about.
    pub file: Option<String>,
    pub message: String,
}

impl fmt::Display for SettingsWarning {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(file) = &self.file {
            write!(f, "[{file}] ")?;
        }
        f.write_str(&self.message)
    }
}

/// Why a project's settings can't be worked out.
#[derive(Debug, thiserror::Error)]
pub enum SettingsError {
    #[error(transparent)]
    Config(Box<ConfigError>),
    #[error(transparent)]
    HostManifest(#[from] HostManifestError),
    #[error(transparent)]
    Mismatch(#[from] SettingMismatch),
}

/// The program was told one thing about what the story means, and `brink.toml`
/// says another. `brink.toml` is used, because two programs that read a project
/// as two languages can't agree on its errors.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SettingMismatch {
    /// The path of `brink.toml`, to show people.
    pub file: String,
    /// The setting's name, which is the same in `brink.toml` and as a flag.
    pub setting: &'static str,
    /// What the program was told.
    pub told: &'static str,
    /// What `brink.toml` comes down to.
    pub configured: &'static str,
    /// Whether `brink.toml` says so itself, or leaves the setting out.
    pub is_written: bool,
}

impl std::error::Error for SettingMismatch {}

impl fmt::Display for SettingMismatch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self {
            file,
            setting,
            told,
            configured,
            is_written,
        } = self;
        write!(f, "`{setting}` can't be set to `{told}` here, because ")?;
        if *is_written {
            write!(f, "{file} says `{setting} = \"{configured}\"`")?;
        } else {
            write!(
                f,
                "{file} doesn't set it, which means `{setting} = \"{configured}\"`"
            )?;
        }
        write!(f, ". Set `{setting}` in brink.toml instead")
    }
}

impl SettingMismatch {
    /// The first setting in `overrides` that `config` disagrees with. `options`
    /// has what `config` comes down to.
    fn find(
        overrides: &OptionOverrides,
        config: &ProjectConfig,
        options: &AnalysisOptions,
        file: &str,
    ) -> Option<Self> {
        let mismatch = |setting, told, configured, is_written| {
            (told != configured).then(|| Self {
                file: file.to_owned(),
                setting,
                told,
                configured,
                is_written,
            })
        };
        let dialect = overrides.dialect.and_then(|told| {
            let is_written = config.dialect.is_some();
            mismatch(
                "dialect",
                dialect_name(told),
                dialect_name(options.dialect),
                is_written,
            )
        });
        dialect.or_else(|| {
            let (told, configured) = (overrides.types?, options.type_policy());
            let is_written = config.types.is_some();
            mismatch(
                "types",
                types_name(told),
                types_name(configured),
                is_written,
            )
        })
    }
}

fn dialect_name(dialect: Dialect) -> &'static str {
    match dialect {
        Dialect::Brink => "brink",
        Dialect::StrictInk => "strict-ink",
    }
}

fn types_name(types: TypePolicy) -> &'static str {
    match types {
        TypePolicy::Gradual => "gradual",
        TypePolicy::Strict => "strict",
    }
}

impl Settings {
    /// `[project] indent`, if `brink.toml` has it.
    #[must_use]
    pub fn indent(&self) -> Option<u8> {
        self.config.as_ref()?.indent
    }

    /// What to tell the author about `brink.toml` that an editor goes on in spite
    /// of.
    #[must_use]
    pub fn notices(&self) -> Vec<String> {
        let dialogue = self.dialogue_error.iter();
        let mut notices: Vec<String> = dialogue
            .map(|message| format!("[dialogue]: {message}"))
            .collect();
        notices.extend(self.warnings.iter().map(|warning| warning.message.clone()));
        let manifest = self.host_manifest_error.iter();
        notices.extend(manifest.map(ToString::to_string));
        if let Some(SettingsError::Mismatch(mismatch)) = &self.error {
            notices.push(mismatch.to_string());
        }
        notices
    }

    /// Work out the settings from the `brink.toml` the program found, if any,
    /// with `overrides` on top. `read` reads the files `brink.toml` names.
    ///
    /// Without a `brink.toml`, `overrides` can choose the dialect and the type
    /// policy. With one they have to match it ([`SettingMismatch`]).
    #[must_use]
    pub fn resolve(
        file: Option<ConfigFile<'_>>,
        overrides: &OptionOverrides,
        read: &dyn Fn(&str) -> Result<String, String>,
    ) -> Self {
        let Some(file) = file else {
            let mut settings = Self::default();
            settings.apply(overrides);
            return settings;
        };
        match brink_project_config::parse_str_at(file.shown, file.text) {
            Ok((config, unknown_keys)) => {
                let mut settings = Self::from_parsed(config, file.key, file.shown, overrides, read);
                settings.warnings.splice(
                    0..0,
                    unknown_keys.into_iter().map(|warning| SettingsWarning {
                        file: Some(file.shown.to_owned()),
                        message: warning.0,
                    }),
                );
                settings
            }
            Err(error) => {
                let mut settings = Self {
                    error: Some(SettingsError::Config(Box::new(error))),
                    ..Self::default()
                };
                settings.apply(overrides);
                settings
            }
        }
    }

    /// [`Self::resolve`] for a `brink.toml` that is already parsed. `key` is
    /// [`ConfigFile::key`].
    #[must_use]
    pub fn from_config(
        config: ProjectConfig,
        key: &str,
        overrides: &OptionOverrides,
        read: &dyn Fn(&str) -> Result<String, String>,
    ) -> Self {
        Self::from_parsed(config, key, key, overrides, read)
    }

    fn from_parsed(
        config: ProjectConfig,
        key: &str,
        shown: &str,
        overrides: &OptionOverrides,
        read: &dyn Fn(&str) -> Result<String, String>,
    ) -> Self {
        let (options, warnings) = AnalysisOptions::from_config(&config);
        let mut settings = Self {
            options,
            host_manifest: config
                .host_manifest
                .as_deref()
                .map(|written| resolve_config_path(key, written)),
            warnings: warnings
                .into_iter()
                .map(|warning| SettingsWarning {
                    file: Some(shown.to_owned()),
                    message: warning.0,
                })
                .collect(),
            ..Self::default()
        };
        if let Some(dialogue) = &config.dialogue {
            settings.apply_dialogue(dialogue, key, read);
        }
        settings.reads.extend(settings.host_manifest.clone());
        let is_optional = overrides.host_manifest == ManifestSource::FromConfigIfLoadable;
        if is_optional || overrides.host_manifest == ManifestSource::FromConfig {
            match load_host_manifest(&config, key, read) {
                Ok(Some(loaded)) => {
                    settings.options.host_manifest = Some(loaded.manifest);
                    settings
                        .warnings
                        .extend(loaded.warnings.into_iter().map(|message| SettingsWarning {
                            file: None,
                            message,
                        }));
                }
                Ok(None) => {}
                Err(error) if is_optional => settings.host_manifest_error = Some(error),
                Err(error) => settings.error = Some(error.into()),
            }
        }
        let mismatch = SettingMismatch::find(overrides, &config, &settings.options, shown);
        if let Some(mismatch) = mismatch {
            settings.error = Some(mismatch.into());
        }
        settings.config = Some(config);
        settings.apply(&OptionOverrides {
            dialect: None,
            types: None,
            ..overrides.clone()
        });
        settings
    }

    fn apply_dialogue(
        &mut self,
        dialogue: &DialogueConfig,
        key: &str,
        read: &dyn Fn(&str) -> Result<String, String>,
    ) {
        let candidates = |written: &str| {
            let mut paths = vec![resolve_config_path(key, written), written.to_owned()];
            paths.dedup();
            paths
        };
        if let Some(file) = &dialogue.file {
            self.reads = candidates(file);
        }
        let read = |path: &str| candidates(path).iter().find_map(|path| read(path).ok());
        match resolve_dialogue_config(dialogue, &read) {
            Ok(dialect) => self.dialogue = Some(dialect),
            Err(message) => self.dialogue_error = Some(message),
        }
    }

    fn apply(&mut self, overrides: &OptionOverrides) {
        let warnings = overrides.apply_to(&mut self.options);
        self.warnings
            .extend(warnings.into_iter().map(|warning| SettingsWarning {
                file: None,
                message: warning.0,
            }));
    }
}

#[cfg(test)]
mod tests {
    use brink_project_config::{Dialect, LintLevel, TypePolicy};

    use super::*;

    const FILE: &str = "[project]\ndialect = \"brink\"\ntypes = \"gradual\"\n\n\
                        [lints]\nE014 = \"deny\"\n\n[host]\nmanifest = \"host.json\"\n";

    fn resolve(text: &str, overrides: &OptionOverrides) -> Settings {
        let file = ConfigFile {
            key: "game/brink.toml",
            shown: "/home/game/brink.toml",
            text,
        };
        Settings::resolve(Some(file), overrides, &|path| {
            if path == "game/host.json" {
                Ok("{\"functoins\": []}".to_owned())
            } else {
                Err("not found".to_owned())
            }
        })
    }

    fn shown(settings: &Settings) -> Vec<String> {
        settings.warnings.iter().map(ToString::to_string).collect()
    }

    #[test]
    fn the_file_supplies_the_settings() {
        let settings = resolve(FILE, &OptionOverrides::default());
        assert_eq!(settings.options.dialect, Dialect::Brink);
        assert_eq!(settings.options.types, Some(TypePolicy::Gradual));
        assert_eq!(
            settings.options.lints.overrides.get("E014"),
            Some(&LintLevel::Deny)
        );
        assert_eq!(settings.host_manifest.as_deref(), Some("game/host.json"));
        assert!(settings.options.host_manifest.is_some());
        assert!(settings.config.is_some());
        assert!(settings.error.is_none());
    }

    #[test]
    fn lint_flags_win_over_the_file() {
        let overrides = OptionOverrides {
            lints: [("E014".to_owned(), LintLevel::Allow)].into(),
            deny_warnings: Some(true),
            debug_info: true,
            host_manifest: ManifestSource::NotLoaded,
            ..OptionOverrides::default()
        };
        let options = resolve(FILE, &overrides).options;
        assert_eq!(options.lints.overrides.get("E014"), Some(&LintLevel::Allow));
        assert!(options.lints.deny_warnings);
        assert!(options.emit_debug_info);
        assert!(options.host_manifest.is_none());
    }

    fn told(dialect: Option<Dialect>, types: Option<TypePolicy>) -> OptionOverrides {
        OptionOverrides {
            dialect,
            types,
            ..OptionOverrides::default()
        }
    }

    #[test]
    fn a_flag_that_says_what_the_file_says_is_fine() {
        let flags = told(Some(Dialect::Brink), Some(TypePolicy::Gradual));
        assert!(resolve(FILE, &flags).error.is_none());

        // Leaving a setting out means the default, which depends on the dialect.
        let flags = told(Some(Dialect::StrictInk), Some(TypePolicy::Gradual));
        assert!(resolve("", &flags).error.is_none());
        let flags = told(None, Some(TypePolicy::Strict));
        let settings = resolve("[project]\ndialect = \"brink\"\n", &flags);
        assert!(settings.error.is_none());
    }

    #[test]
    fn a_flag_that_contradicts_the_file_is_an_error_and_the_file_is_used() {
        let settings = resolve(FILE, &told(Some(Dialect::StrictInk), None));
        assert_eq!(settings.options.dialect, Dialect::Brink);
        assert!(settings.config.is_some());
        assert_eq!(
            settings.error.expect("they differ").to_string(),
            "`dialect` can't be set to `strict-ink` here, because /home/game/brink.toml \
             says `dialect = \"brink\"`. Set `dialect` in brink.toml instead"
        );

        let settings = resolve("", &told(None, Some(TypePolicy::Strict)));
        assert_eq!(settings.options.type_policy(), TypePolicy::Gradual);
        assert_eq!(
            settings.error.expect("they differ").to_string(),
            "`types` can't be set to `strict` here, because /home/game/brink.toml \
             doesn't set it, which means `types = \"gradual\"`. Set `types` in brink.toml \
             instead"
        );
    }

    #[test]
    fn a_registered_manifest_is_used_and_the_files_is_not_read() {
        let overrides = OptionOverrides {
            host_manifest: ManifestSource::Registered(brink_ir::HostManifest::default()),
            ..OptionOverrides::default()
        };
        let settings = resolve("[host]\nmanifest = \"missing.json\"\n", &overrides);
        assert!(settings.error.is_none(), "{:?}", settings.error);
        assert!(settings.options.host_manifest.is_some());
    }

    #[test]
    fn a_warning_names_the_file_it_is_about() {
        let overrides = OptionOverrides {
            lints: [("E9998".to_owned(), LintLevel::Deny)].into(),
            ..OptionOverrides::default()
        };
        let text = format!("typo = 1\n{}", FILE.replace("E014", "E9999"));
        let warnings = shown(&resolve(&text, &overrides));
        let starts = [
            "[/home/game/brink.toml] unknown",
            "[/home/game/brink.toml] [lints] `E9999`",
            "unknown key `functoins` in host manifest `game/host.json`",
            "[lints] `E9998`",
        ];
        assert_eq!(warnings.len(), starts.len(), "{warnings:?}");
        for (warning, start) in warnings.iter().zip(starts) {
            assert!(warning.starts_with(start), "{warnings:?}");
        }
    }

    #[test]
    fn a_program_can_go_on_without_a_manifest_that_cannot_be_loaded() {
        let overrides = OptionOverrides {
            host_manifest: ManifestSource::FromConfigIfLoadable,
            ..OptionOverrides::default()
        };
        let settings = resolve("[host]\nmanifest = \"missing.json\"\n", &overrides);
        assert!(settings.error.is_none());
        let error = settings.host_manifest_error.expect("is reported");
        assert!(error.to_string().contains("missing.json"), "{error}");
    }

    #[test]
    fn flags_still_apply_when_the_file_cannot_be_parsed() {
        let overrides = OptionOverrides {
            dialect: Some(Dialect::Brink),
            ..OptionOverrides::default()
        };
        let settings = resolve("[project", &overrides);
        assert_eq!(settings.options.dialect, Dialect::Brink);
        assert!(settings.config.is_none());
        let error = settings.error.expect("the file is not TOML").to_string();
        assert!(error.contains("/home/game/brink.toml"), "{error}");
    }

    #[test]
    fn the_rest_of_the_file_still_applies_when_its_manifest_is_missing() {
        let settings = resolve(
            "[project]\ndialect = \"brink\"\n\n[host]\nmanifest = \"missing.json\"\n",
            &OptionOverrides::default(),
        );
        assert_eq!(settings.options.dialect, Dialect::Brink);
        assert_eq!(settings.host_manifest.as_deref(), Some("game/missing.json"));
        assert!(matches!(
            settings.error,
            Some(SettingsError::HostManifest(_))
        ));
    }

    #[test]
    fn the_dialogue_file_is_read_from_the_folder_of_the_file() {
        let text = "[dialogue]\npreset = \"at-cue\"\n";
        let settings = resolve(text, &OptionOverrides::default());
        assert_eq!(settings.dialogue.expect("resolves").name, "at-cue");
        assert_eq!(settings.reads, [""; 0]);

        let text = "dialogue = \"lines.json\"\n\n[host]\nmanifest = \"host.json\"\n";
        let settings = resolve(text, &OptionOverrides::default());
        assert!(settings.dialogue.is_none());
        let error = settings.dialogue_error.expect("there is no such file");
        assert!(error.contains("lines.json"), "{error}");
        assert!(settings.error.is_none(), "a compile doesn't need it");
        assert_eq!(
            settings.reads,
            ["game/lines.json", "lines.json", "game/host.json"]
        );
    }

    #[test]
    fn flags_are_enough_without_a_file() {
        let overrides = OptionOverrides {
            dialect: Some(Dialect::Brink),
            ..OptionOverrides::default()
        };
        let settings = Settings::resolve(None, &overrides, &|_| Err(String::new()));
        assert_eq!(settings.options.dialect, Dialect::Brink);
        assert_eq!(settings.options.types, None);
        assert!(settings.warnings.is_empty() && settings.error.is_none());
    }
}
