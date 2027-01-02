//! [`brink_ir::Layout::Ink`] puts containers where ink's own compiler puts
//! them (#3538).
//!
//! The expected JSON in `tests/fixtures/ink_json/` is inkjs's. To add a case,
//! write its `story.ink` and run `node tools/inkjs-oracle/compile.mjs` on it.
//! `tools/inkjs-oracle/compare-ink-json.mjs` does the same over a whole corpus.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use brink_codegen_json::EmitError;
use brink_db::ProjectDb;
use brink_format::{Opcode, SequenceKind, StoryData};
use brink_json::InkJson;
use brink_test_harness::ink_json::{InkJsonError, compile_to_ink_json};
use serde_json::Value;

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..")
}

/// The entry of every case under `root`, in a fixed order.
fn stories(root: &Path, name: &str) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = brink_source_tree::Walk::new(root)
        .flatten()
        .filter(|entry| entry.file_name() == name)
        .map(|entry| entry.path().to_path_buf())
        .collect();
    found.sort();
    assert!(!found.is_empty(), "no {name} under {}", root.display());
    found
}

fn fixture(path: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/ink_json")
        .join(path)
}

/// brink's ink JSON for `story`.
#[expect(clippy::expect_used, reason = "a test helper")]
fn actual(story: &Path) -> Value {
    let json = compile_to_ink_json(story).expect("compiles");
    serde_json::to_value(json).expect("serialize")
}

/// inkjs's JSON for the `story.ink` next to `story`.
#[expect(clippy::expect_used, reason = "a test helper")]
fn expected(story: &Path) -> Value {
    let json = std::fs::read(story.with_file_name("inkjs.json")).expect("inkjs.json");
    serde_json::from_slice(&json).expect("valid JSON")
}

#[test]
fn small_stories_match_inkjs_exactly() {
    for story in stories(&fixture(""), "story.ink") {
        assert_eq!(actual(&story), expected(&story), "{}", story.display());
    }
}

/// What ink adds to the seed of each shuffle under `container`: the sum of the
/// characters in its path.
fn shuffles_in_json(container: &Value, path: &str, found: &mut BTreeSet<i32>) {
    let Some(elements) = container.as_array() else {
        return;
    };
    if elements.iter().any(|e| e == "seq") {
        found.insert(path.bytes().map(i32::from).sum());
    }
    let join = |name: &str| match path {
        "" => name.to_owned(),
        _ => format!("{path}.{name}"),
    };
    let (last, contents) = elements.split_last().unwrap_or((&Value::Null, &[]));
    for (i, e) in contents.iter().enumerate() {
        // A container with a name of its own isn't known by its place.
        let name = e.as_array().and_then(|c| c.last()?.get("#n")?.as_str());
        shuffles_in_json(e, &join(name.unwrap_or(&i.to_string())), found);
    }
    for (name, e) in last.as_object().into_iter().flatten() {
        shuffles_in_json(e, &join(name), found);
    }
}

/// What brink adds to the seed of each shuffle in `story`.
#[expect(clippy::expect_used, reason = "a test helper")]
fn shuffles_in_story(story: &StoryData) -> BTreeSet<i32> {
    let hashes: BTreeMap<_, _> = story
        .containers
        .iter()
        .map(|c| (c.id, c.path_hash))
        .collect();
    let mut found = BTreeSet::new();
    for c in &story.containers {
        let (mut at, mut pushed) = (0, None);
        while at < c.bytecode.len() {
            match Opcode::decode(&c.bytecode, &mut at).expect("valid bytecode") {
                Opcode::Sequence(SequenceKind::Shuffle, _) => {
                    found.insert(c.path_hash);
                }
                Opcode::PushDivertTarget(id) => pushed = Some(id),
                Opcode::ShuffleIndexOf => {
                    found.extend(pushed.and_then(|id| hashes.get(&id)));
                }
                _ => {}
            }
        }
    }
    found
}

/// ink picks from a shuffle by its place in ink's layout, so brink has to seed
/// it with that place.
#[test]
fn shuffles_have_the_seeds_ink_gives_them() {
    let mut count = 0;
    for story in stories(&fixture(""), "story.ink") {
        let mut inks = BTreeSet::new();
        shuffles_in_json(&expected(&story)["root"], "", &mut inks);
        let compiled = brink_compiler::compile_path(&story).expect("compiles");
        let brinks = shuffles_in_story(&compiled.data);
        assert_eq!(brinks, inks, "{}", story.display());
        count += inks.len();
    }
    assert!(count > 20, "only {count} shuffles in the fixtures");
}

/// A shuffle that can't be found in ink's layout keeps a seed of brink's own,
/// without an error. That mustn't happen where there is a layout.
#[test]
fn every_shuffle_is_found_in_the_layout() {
    let tests = repo().join("tests");
    let ink = ["tier1", "tier2", "tier3", "tier4-generated"]
        .map(|tier| stories(&tests.join(tier), "story.ink"));
    let native = [
        stories(&tests.join("tier1-native"), "story.brink"),
        stories(&fixture(""), "story.brink"),
    ];
    let mut count = 0;
    for story in ink.into_iter().chain(native).flatten() {
        let Ok(json) = compile_to_ink_json(&story) else {
            continue;
        };
        let json = serde_json::to_value(json).expect("serialize");
        let mut laid_out = BTreeSet::new();
        shuffles_in_json(&json["root"], "", &mut laid_out);
        let compiled = brink_compiler::compile_path(&story).expect("compiles");
        let seeded = shuffles_in_story(&compiled.data);
        assert_eq!(seeded, laid_out, "{}", story.display());
        count += seeded.len();
    }
    assert!(count > 10, "only {count} shuffles in the corpus");
}

/// inkjs's JSON has every kind of element these types know, so reading it and
/// writing it again loses nothing.
#[test]
fn json_from_inkjs_survives_a_round_trip() {
    for story in stories(&fixture(""), "story.ink") {
        let json = expected(&story);
        let read: InkJson = serde_json::from_value(json.clone()).expect("read");
        let written = serde_json::to_value(read).expect("write");
        assert_eq!(written, json, "{}", story.display());
    }
}

/// Only the knot: a `.brink` story starts in `flow main`, and ink has no such
/// knot.
#[test]
fn a_flow_matches_the_same_knot_in_ink() {
    let story = fixture("both-languages/story.brink");
    let knot = |json: &Value| {
        let named = json["root"].as_array().and_then(|root| root.last());
        let knot = &named.expect("named content")["k"];
        assert!(knot.is_array());
        // `* go {` keeps the space before the brace in the choice's text, which
        // `* go` at the end of a line doesn't have. It moves nothing.
        knot.to_string()
            .replace("^go ", "^go")
            .replace("^stay ", "^stay")
    };
    assert_eq!(knot(&actual(&story)), knot(&expected(&story)));
}

/// Every story that compiles can be laid out like ink, and the result holds
/// together: no path leads nowhere.
#[test]
fn every_ink_story_has_a_layout() {
    for tier in ["tier1", "tier2", "tier3", "tier4-generated"] {
        for story in stories(&repo().join("tests").join(tier), "story.ink") {
            let result = compile_to_ink_json(&story);
            if brink_compiler::compile_path(&story).is_ok() {
                assert!(
                    result.is_ok(),
                    "{}: {:?}",
                    story.display(),
                    result.err().map(|e| e.to_string())
                );
            } else {
                assert!(result.is_err(), "{}", story.display());
            }
        }
    }
}

/// A `.brink` story may use things ink doesn't have. That's the only reason it
/// may fail.
#[test]
fn every_native_story_has_a_layout_or_says_why_not() {
    for story in stories(&repo().join("tests/tier1-native"), "story.brink") {
        let result = compile_to_ink_json(&story);
        assert!(
            !matches!(result, Err(InkJsonError::Emit(EmitError::Layout(_)))),
            "{}: {:?}",
            story.display(),
            result.err().map(|e| e.to_string())
        );
    }
}

#[test]
fn what_ink_lacks_is_an_error() {
    let story = repo().join("tests/tier1-native/or-coalescing/story.brink");
    let result = compile_to_ink_json(&story);
    assert!(
        matches!(result, Err(InkJsonError::Emit(EmitError::Unsupported(_)))),
        "{:?}",
        result.map_err(|e| e.to_string())
    );
}

/// The two layouts share a db. Asking for one must not change the other, in
/// either order, before or after an edit.
#[test]
fn the_layouts_do_not_affect_each_other() {
    const ONE: &str =
        "-> a\n=== a ===\nA {one|two}.\n* Pick {~x|y}\n- -> b\n=== b ===\nB.\n-> END\n";
    const TWO: &str =
        "-> a\n=== a ===\nA {one|two}.\n* Pick {~x|y}\n- -> b\n=== b ===\nB {&p|q}.\n-> END\n";

    fn brink(db: &ProjectDb) -> StoryData {
        let story = db.story_data().and_then(|p| p.story.clone());
        story.expect("compiles").as_ref().clone()
    }
    fn ink(db: &ProjectDb) -> String {
        let program = db.ink_layout().and_then(|p| p.program.clone());
        let json = brink_codegen_json::emit(&program.expect("compiles")).expect("emits");
        serde_json::to_string(&json).expect("serialize")
    }
    fn open(source: &str) -> ProjectDb {
        let mut db = ProjectDb::new();
        db.set_file("story.ink", source.to_owned());
        db.set_entry("story.ink");
        db
    }

    let (brink_one, brink_two) = (brink(&open(ONE)), brink(&open(TWO)));
    let (ink_one, ink_two) = (ink(&open(ONE)), ink(&open(TWO)));
    assert_ne!(ink_one, ink_two);

    let mut db = open(ONE);
    assert_eq!(brink(&db), brink_one);
    assert_eq!(ink(&db), ink_one);
    assert_eq!(brink(&db), brink_one);
    db.set_file("story.ink", TWO.to_owned());
    assert_eq!(ink(&db), ink_two);
    assert_eq!(brink(&db), brink_two);
}
