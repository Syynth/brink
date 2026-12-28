//! Reading a host manifest, and finding the keys in it that mean nothing.

use brink_ir::HostManifest;
use serde_json::Value;

/// Parse a host manifest: the JSON `set_host_manifest` takes, so a file and a
/// registered manifest mean the same thing.
///
/// Also lists the keys in it that mean nothing, each with its path, such as
/// `types[2].vaules`. Parsing ignores those, so that a host can keep data of
/// its own in the file, but a misspelled key looks just the same (#3690).
pub(crate) fn parse(text: &str) -> Result<(HostManifest, Vec<String>), serde_json::Error> {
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
}
