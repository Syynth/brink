//! Loading the host manifest that `brink.toml` names, and finding the keys in
//! it that mean nothing.

use std::path::Path;

use brink_ir::HostManifest;
use brink_project_config::ProjectConfig;
use serde_json::Value;

/// Why the host manifest `brink.toml` names could not be loaded.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum HostManifestError {
    /// The file could not be read: it does not exist, or the mount cannot
    /// reach it.
    #[error(
        "host manifest `{path}` (named by `[host] manifest` in {config}) could not be read: {reason}"
    )]
    Unreadable {
        config: String,
        path: String,
        reason: String,
    },
    /// The file is not a host manifest: bad JSON, or JSON of the wrong
    /// shape. `line`/`column` are inside the manifest, 1-based.
    #[error(
        "host manifest `{path}` (named by `[host] manifest` in {config}) is not a valid manifest at line {line}, column {column}: {message}"
    )]
    Malformed {
        config: String,
        path: String,
        line: usize,
        column: usize,
        message: String,
    },
}

/// Where a `[host] manifest` path points: relative to the directory of the
/// `brink.toml` that names it (`config_path`, a tree key or a filesystem
/// path — whichever the caller reads with), with `.` and `..` folded so
/// the result is the key a reader expects. A `..` that climbs above where
/// `config_path` starts is kept: on a native mount the manifest may live
/// beside the source tree, in a build-output folder. An absolute path is
/// taken as written.
#[must_use]
pub fn resolve_config_path(config_path: &str, written: &str) -> String {
    if Path::new(written).is_absolute() {
        return written.to_owned();
    }
    // `/brink.toml`'s directory is `/`, not the empty string.
    let dir = config_path
        .rfind('/')
        .map_or("", |i| if i == 0 { "/" } else { &config_path[..i] });
    let rooted = dir.starts_with('/');
    let mut parts: Vec<&str> = Vec::new();
    for part in dir.split('/').chain(written.split('/')) {
        match part {
            "" | "." => {}
            ".." => match parts.last() {
                Some(&last) if last != ".." => {
                    parts.pop();
                }
                // Nothing above a filesystem root to climb into.
                _ if rooted => {}
                _ => parts.push(".."),
            },
            _ => parts.push(part),
        }
    }
    let joined = parts.join("/");
    if rooted { format!("/{joined}") } else { joined }
}

/// What [`load_host_manifest`] read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadedHostManifest {
    pub manifest: HostManifest,
    /// One for each key in the file that means nothing, and so may be a typo
    /// (#3690). They're for the author: show them where the warnings about
    /// `brink.toml` itself go.
    pub warnings: Vec<String>,
}

/// Load the host manifest `config` names — **the** loader: the CLI's build
/// (`project::open`), its `ide` commands, the language server and the
/// studios all read through this one function, each with its own `read`
/// (a source tree, the disk, an editor's unsaved buffers), so a manifest
/// means the same thing to every one of them (decision log 2026-10-09).
///
/// `config_path` is the `brink.toml` that `config` was parsed from, as
/// `read` names files. `Ok(None)` when `config` names no manifest.
///
/// # Errors
///
/// [`HostManifestError`] when the named file cannot be read or is not a
/// manifest. What that costs is the caller's call: a build fails, an
/// editor warns and carries on without one.
pub fn load_host_manifest(
    config: &ProjectConfig,
    config_path: &str,
    read: &dyn Fn(&str) -> Result<String, String>,
) -> Result<Option<LoadedHostManifest>, HostManifestError> {
    let Some(written) = config.host_manifest.as_deref() else {
        return Ok(None);
    };
    let path = resolve_config_path(config_path, written);
    let text = read(&path).map_err(|reason| HostManifestError::Unreadable {
        config: config_path.to_owned(),
        path: path.clone(),
        reason,
    })?;
    match parse(&text) {
        Ok((manifest, unknown_keys)) => Ok(Some(LoadedHostManifest {
            manifest,
            warnings: unknown_keys
                .iter()
                .map(|key| format!("unknown key `{key}` in host manifest `{path}`"))
                .collect(),
        })),
        Err(e) => Err(HostManifestError::Malformed {
            config: config_path.to_owned(),
            path,
            line: e.line(),
            column: e.column(),
            message: e.to_string(),
        }),
    }
}

/// Parse a host manifest: the JSON `set_host_manifest` takes, so a file and a
/// registered manifest mean the same thing.
///
/// Also lists the keys in it that mean nothing, each with its path, such as
/// `types[2].vaules`. Parsing ignores those, so that a host can keep data of
/// its own in the file, but a misspelled key looks just the same (#3690).
fn parse(text: &str) -> Result<(HostManifest, Vec<String>), serde_json::Error> {
    let manifest: HostManifest = serde_json::from_str(text)?;
    let mut written: Value = serde_json::from_str(text)?;
    normalize(&mut written);
    let mut unknown = Vec::new();
    // Written out again, a manifest has every key that was understood.
    let known = serde_json::to_value(&manifest)?;
    collect_unknown_keys(&written, &known, "", &mut unknown);
    Ok((manifest, unknown))
}

/// Account for the keys that are known, but not written out again.
fn normalize(manifest: &mut Value) {
    for external in members(manifest, "externals") {
        if let Some(external) = external.as_object_mut() {
            // Read by `bevy-brink`, from the same file.
            external.remove("effects");
        }
        for param in members(external, "params") {
            if let Some(param) = param.as_object_mut()
                && let Some(ty) = param.remove("type")
            {
                param.insert("ty".to_owned(), ty);
            }
        }
    }
}

fn members<'a>(object: &'a mut Value, key: &str) -> impl Iterator<Item = &'a mut Value> {
    object
        .get_mut(key)
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
}

fn collect_unknown_keys(written: &Value, known: &Value, path: &str, unknown: &mut Vec<String>) {
    match (written, known) {
        (Value::Object(written), Value::Object(known)) => {
            for (key, value) in written {
                let path = if path.is_empty() {
                    key.clone()
                } else {
                    format!("{path}.{key}")
                };
                match known.get(key) {
                    Some(known) => collect_unknown_keys(value, known, &path, unknown),
                    // An optional key set to `null` may not be written out.
                    None if value.is_null() => {}
                    None => unknown.push(path),
                }
            }
        }
        (Value::Array(written), Value::Array(known)) => {
            for (index, (written, known)) in written.iter().zip(known).enumerate() {
                collect_unknown_keys(written, known, &format!("{path}[{index}]"), unknown);
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::{load_host_manifest, resolve_config_path};

    fn unknown(json: &str) -> Vec<String> {
        super::parse(json).expect("parses").1
    }

    #[test]
    fn unknown_keys_are_listed_with_their_paths() {
        let json = r#"{
            "externs": [],
            "externals": [
                { "name": "a", "retuns": "int" },
                { "name": "b",
                  "params": [{ "name": "x" }, { "name": "y", "typ": "int", "colour": null }],
                  "widgets": [{ "group": [0, 1], "type": "map", "contxt": { "map": 1 } }] }
            ],
            "types": [
                { "name": "t", "base": "int", "vaules": { "source": "host" } },
                { "name": "u", "base": "int", "constraint": { "kind": "range", "mn": 1 } },
                { "name": "v", "base": "int", "widget": { "kind": "slider", "step": 5 },
                  "values": { "source": "static", "items": [
                    { "value": "1", "label": "One" },
                    { "value": "2", "label": "Two", "detial": "the second" }
                  ] } }
            ],
            "markup": [{ "name": "shake", "attrs": [{ "name": "level", "type": "int" }] }]
        }"#;
        let mut found = unknown(json);
        found.sort();
        assert_eq!(
            found,
            [
                "externals[0].retuns",
                "externals[1].params[1].typ",
                "externals[1].widgets[0].contxt",
                "externs",
                // Only a param's type key can also be written `type`.
                "markup[0].attrs[0].type",
                "types[0].vaules",
                "types[1].constraint.mn",
                "types[2].values.items[1].detial",
                "types[2].widget.step",
            ]
        );
    }

    #[test]
    fn every_known_key_is_known() {
        let json = r#"{
            "externals": [{
                "name": "a", "returns": "int", "kind": "query", "doc": "d", "path": ["p"],
                "params": [{ "name": "x", "ty": "int" }, { "name": "y", "type": "int" }],
                "widgets": [{ "group": [0], "type": "map", "surface": "modal", "context": { "map": 1 } }],
                "effects": { "reads": ["Transform"], "writes": [], "detect": { "Transform": true } }
            }],
            "types": [
                { "name": "t", "base": "int", "widget": { "kind": "w" },
                  "constraint": { "kind": "range", "min": 1, "max": 2 },
                  "values": { "source": "static", "items": [{ "value": "1", "label": "l", "detail": "d" }] } },
                { "name": "u", "base": "string", "values": { "source": "host" },
                  "constraint": { "kind": "enum", "values": ["a"] } },
                { "name": "v", "base": "string", "constraint": { "kind": "regex", "pattern": "a+" } }
            ],
            "markup": [{ "name": "shake", "attrs": [
                { "name": "level", "required": true, "ty": "int" }, { "name": "by", "ty": null }
            ] }]
        }"#;
        let found = unknown(json);
        assert!(found.is_empty(), "{found:?}");
    }

    /// #3690: a misspelled key doesn't fail the load, but it's reported.
    #[test]
    fn an_unknown_key_in_a_manifest_is_a_warning() {
        let (config, _) = brink_project_config::parse_str_at(
            "game/brink.toml",
            "[host]\nmanifest = \"build/host.json\"\n",
        )
        .expect("a config");
        let text = r#"{ "types": [ { "name": "Verb", "base": "int", "vaules": {} } ] }"#;
        let loaded = load_host_manifest(&config, "game/brink.toml", &|_| Ok(text.to_owned()))
            .expect("loads")
            .expect("the config names one");
        assert_eq!(loaded.manifest.types[0].name, "Verb");
        assert_eq!(
            loaded.warnings,
            ["unknown key `types[0].vaules` in host manifest `game/build/host.json`"]
        );
    }

    #[test]
    fn a_manifest_path_is_relative_to_its_brink_toml() {
        assert_eq!(
            resolve_config_path("brink.toml", "build/host.json"),
            "build/host.json"
        );
        assert_eq!(
            resolve_config_path("game/brink.toml", "./host.json"),
            "game/host.json"
        );
        assert_eq!(
            resolve_config_path("game/brink.toml", "../build/host.json"),
            "build/host.json"
        );
        assert_eq!(
            resolve_config_path("brink.toml", "../build/host.json"),
            "../build/host.json",
            "climbing out of the tree is kept for a native mount to resolve"
        );
        assert_eq!(
            resolve_config_path("/proj/ink/brink.toml", "../build/host.json"),
            "/proj/build/host.json"
        );
        assert_eq!(
            resolve_config_path("/brink.toml", "../../x.json"),
            "/x.json"
        );
        assert_eq!(
            resolve_config_path("brink.toml", "/abs/host.json"),
            "/abs/host.json"
        );
    }
}
