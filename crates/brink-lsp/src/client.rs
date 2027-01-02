//! What the client says when it starts: which folders are open, and the settings
//! it has for the server (`initializationOptions`).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use brink_db::{Dialect, LintLevel, TypePolicy};
use brink_environment::OptionOverrides;
use tower_lsp::lsp_types::{FileSystemWatcher, GlobPattern, InitializeParams, OneOf, Url};

/// What the client told the server when it started.
#[derive(Debug, Clone, Default)]
pub struct ClientSettings {
    /// The folders that are open in the editor.
    pub folders: Vec<PathBuf>,
    pub overrides: OptionOverrides,
    /// The folders outside a project that it may include files from.
    pub allowed_includes: Vec<PathBuf>,
    /// Whether the client can watch a file by its name in a given folder.
    pub takes_relative_patterns: bool,
}

impl ClientSettings {
    pub fn of(params: &InitializeParams) -> Self {
        let folders = open_folders(params);
        let overrides = overrides(params);
        for warning in overrides.apply_to(&mut brink_db::AnalysisOptions::default()) {
            tracing::warn!("initializationOptions: {}", warning.0);
        }
        Self {
            allowed_includes: allowed_includes(params, folders.first()),
            takes_relative_patterns: takes_relative_patterns(params),
            folders,
            overrides,
        }
    }
}

fn open_folders(params: &InitializeParams) -> Vec<PathBuf> {
    let folders = params.workspace_folders.iter().flatten();
    let folders: Vec<PathBuf> = folders
        .filter_map(|folder| folder.uri.to_file_path().ok())
        .collect();
    if !folders.is_empty() {
        return folders;
    }
    // Older clients only send this.
    let root = params.root_uri.as_ref();
    root.and_then(|root| root.to_file_path().ok())
        .into_iter()
        .collect()
}

fn option<'a>(params: &'a InitializeParams, key: &str) -> Option<&'a serde_json::Value> {
    params.initialization_options.as_ref()?.get(key)
}

/// `allowInclude`: a list of folders. A relative one starts at the first folder
/// that is open.
fn allowed_includes(params: &InitializeParams, first: Option<&PathBuf>) -> Vec<PathBuf> {
    let Some(value) = option(params, "allowInclude") else {
        return Vec::new();
    };
    let Some(folders) = value.as_array() else {
        tracing::warn!("initializationOptions.allowInclude: expected a list, got {value}, ignored");
        return Vec::new();
    };
    let mut allowed = Vec::new();
    for folder in folders {
        if let Some(folder) = folder.as_str() {
            allowed.push(first.map_or(folder.into(), |first| first.join(folder)));
        } else {
            tracing::warn!(
                "initializationOptions.allowInclude: expected a folder, got {folder}, ignored"
            );
        }
    }
    allowed
}

/// An option's text. `None` if the client doesn't set it, or to something else.
fn text_option<'a>(params: &'a InitializeParams, key: &str) -> Option<&'a str> {
    option(params, key)?.as_str()
}

fn bool_option(params: &InitializeParams, key: &str) -> Option<bool> {
    let value = option(params, key)?;
    if value.as_bool().is_none() {
        tracing::warn!("initializationOptions.{key}: expected a boolean, got {value}, ignored");
    }
    value.as_bool()
}

/// `lints`: `{ "<CODE>": "deny" | "warn" | "allow" | "info" | "hint" }`, the same
/// words as in `brink.toml`'s `[lints]`. Whether a code exists is checked where
/// the settings are worked out.
fn lint_options(params: &InitializeParams) -> BTreeMap<String, LintLevel> {
    let Some(value) = option(params, "lints") else {
        return BTreeMap::new();
    };
    let Some(levels) = value.as_object() else {
        tracing::warn!("initializationOptions.lints: expected an object, got {value}, ignored");
        return BTreeMap::new();
    };
    let level = |(code, value): (&String, &serde_json::Value)| {
        let level = match value.as_str() {
            Some("deny") => LintLevel::Deny,
            Some("warn") => LintLevel::Warn,
            Some("allow") => LintLevel::Allow,
            Some("info") => LintLevel::Info,
            Some("hint") => LintLevel::Hint,
            _ => {
                tracing::warn!(
                    "initializationOptions.lints.{code}: expected \"allow\" | \"warn\" | \"deny\" | \"info\" | \"hint\", ignored"
                );
                return None;
            }
        };
        Some((code.clone(), level))
    };
    levels.iter().filter_map(level).collect()
}

fn overrides(params: &InitializeParams) -> OptionOverrides {
    OptionOverrides {
        dialect: text_option(params, "dialect").map(|dialect| match dialect {
            "brink" => Dialect::Brink,
            _ => Dialect::StrictInk,
        }),
        // A typo counts as unset, so that it can't turn strict types off.
        types: text_option(params, "types").and_then(|types| match types {
            "strict" => Some(TypePolicy::Strict),
            "gradual" => Some(TypePolicy::Gradual),
            _ => None,
        }),
        lints: lint_options(params),
        deny_warnings: bool_option(params, "denyWarnings"),
        ..OptionOverrides::default()
    }
}

fn takes_relative_patterns(params: &InitializeParams) -> bool {
    let workspace = params.capabilities.workspace.as_ref();
    workspace
        .and_then(|workspace| workspace.did_change_watched_files.as_ref())
        .and_then(|watching| watching.relative_pattern_support)
        .unwrap_or(false)
}

/// How to ask the client to watch one file. In a pattern, a path outside the
/// folders that are open only works for clients that take relative patterns.
pub fn watcher(path: &Path, relative: bool) -> Option<FileSystemWatcher> {
    let glob_pattern = if relative {
        let name = path.file_name()?.to_string_lossy().into_owned();
        let base = Url::from_directory_path(path.parent()?).ok()?;
        GlobPattern::Relative(tower_lsp::lsp_types::RelativePattern {
            base_uri: OneOf::Right(base),
            pattern: name,
        })
    } else {
        GlobPattern::String(path.to_string_lossy().replace('\\', "/"))
    };
    Some(FileSystemWatcher {
        glob_pattern,
        kind: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_is_watched_from_its_own_folder_where_the_client_allows() {
        let path = Path::new("/proj/build/host.json");
        let relative = watcher(path, true).expect("watchable").glob_pattern;
        assert!(
            matches!(
                &relative,
                GlobPattern::Relative(pattern)
                    if pattern.pattern == "host.json"
                        && matches!(&pattern.base_uri, OneOf::Right(url) if url.path() == "/proj/build/")
            ),
            "{relative:?}"
        );
        let absolute = watcher(path, false).expect("watchable").glob_pattern;
        assert!(
            matches!(&absolute, GlobPattern::String(path) if path == "/proj/build/host.json"),
            "{absolute:?}"
        );
    }

    #[test]
    fn allowed_folders_start_at_the_open_one() {
        let params = InitializeParams {
            initialization_options: Some(serde_json::json!({
                "allowInclude": ["../shared", "/lib", 3]
            })),
            ..InitializeParams::default()
        };
        let first = PathBuf::from("/work/game");
        assert_eq!(
            allowed_includes(&params, Some(&first)),
            [PathBuf::from("/work/game/../shared"), PathBuf::from("/lib")]
        );
    }
}
