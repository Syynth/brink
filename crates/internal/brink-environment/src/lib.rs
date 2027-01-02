//! The rules of a brink project (`docs/live-project-plan.md`).
//!
//! What the settings in `brink.toml` and a program's own flags add up to, which
//! checks a file gets, what an `INCLUDE` path means, and which module a file is.
//! They are functions of what they are given: this crate reads no files and
//! remembers nothing. `brink-db` holds the project and uses these rules.
//!
//! [`Environment`] is everything a story is compiled from, as one value that can
//! be stored, compared and hashed (#1306): the files, `brink.toml` included, the
//! main file, the program's own flags and a reserved slot for external modules
//! (#1093). Compiling one needs nothing else. It is made from the live project.

mod dialogue;
mod environment;
mod host_manifest;
mod include_graph;
mod include_path;
mod lints;
mod modules;
mod options;
mod overrides;
mod rules;
mod settings;
mod stdlib;

pub use dialogue::resolve_dialogue_config;
pub use environment::{ContentHash, ContentStore, EnvHash, Environment, ResolvedDep};
pub use host_manifest::{
    HostManifestError, LoadedHostManifest, load_host_manifest, resolve_config_path,
};
pub use include_graph::{IncludeGraph, main_files};
pub use include_path::{
    compute_relative_path, is_allowed_include, is_outside_folder, resolve_include_path,
};
pub use lints::{LintPolicy, effective_severity};
pub use modules::{
    FileModuleInput, conventions_pointer_key, file_stem, native_module_path, resolve_modules,
    root_relative_key,
};
pub use options::{AnalysisOptions, is_path_shaped_conventions_pointer};
pub use overrides::{ManifestSource, OptionOverrides};
pub use rules::{RuleSet, checks_for, resolve_type_policy};
pub use settings::{ConfigFile, SettingMismatch, Settings, SettingsError, SettingsWarning};
pub use stdlib::{stdlib_library, stdlib_sources};
