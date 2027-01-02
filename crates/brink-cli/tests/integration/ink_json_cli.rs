//! `brink compile -o story.json` writes ink's own format, for strict ink only.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

#[expect(clippy::unwrap_used, reason = "test fixture setup")]
fn project(tag: &str, files: &[(&str, &str)]) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("brink-ink-json-{}-{tag}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    for (path, text) in files {
        fs::write(dir.join(path), text).unwrap();
    }
    dir
}

#[expect(clippy::unwrap_used, reason = "a test helper")]
fn brink(dir: &Path, args: &[&str]) -> Output {
    let mut brink = Command::new(env!("CARGO_BIN_EXE_brink"));
    brink.current_dir(dir).args(args).output().unwrap()
}

/// The command fails, says `why`, and leaves no file behind.
fn assert_refused(dir: &Path, args: &[&str], why: &str) {
    let out = brink(dir, args);
    let said = [out.stdout, out.stderr].concat();
    let said = String::from_utf8_lossy(&said);
    assert!(!out.status.success(), "{args:?}: {said}");
    assert!(said.contains(why), "{args:?}: {said}");
    assert!(!dir.join("out.json").exists(), "{args:?}");
}

#[test]
fn a_story_and_what_it_includes_become_one_json_file() {
    let files = [
        ("main.ink", "INCLUDE there.ink\nHi. -> there\n"),
        ("there.ink", "== there\nYou are there.\n-> END\n"),
    ];
    let dir = project("includes", &files);
    let out = brink(&dir, &["compile", "main.ink", "-o", "out.json"]);
    assert!(out.status.success(), "{out:?}");

    let json = fs::read(dir.join("out.json")).unwrap();
    let json: serde_json::Value = serde_json::from_slice(&json).unwrap();
    assert_eq!(json["inkVersion"], 21);
    let knots = json["root"].as_array().and_then(|root| root.last());
    let there = knots.unwrap()["there"].to_string();
    assert!(there.contains("^You are there."), "{json}");
    fs::remove_dir_all(&dir).ok();
}

#[test]
fn a_story_with_an_error_leaves_no_file() {
    let dir = project("error", &[("main.ink", "-> nowhere\n")]);
    assert_refused(&dir, &["compile", "main.ink", "-o", "out.json"], "[E024]");
    fs::remove_dir_all(&dir).ok();
}

#[test]
fn only_strict_ink_can_be_json() {
    const WHY: &str = "only an `.ink` story in the `strict-ink` dialect";
    let files = [
        ("main.ink", "Hi.\n-> END\n"),
        ("main.brink", "flow main() {\n  Hi.\n  -> END\n}\n"),
    ];
    let dir = project("strict", &files);
    assert_refused(&dir, &["compile", "main.brink", "-o", "out.json"], WHY);
    let flag = [
        "compile",
        "main.ink",
        "--dialect",
        "brink",
        "-o",
        "out.json",
    ];
    assert_refused(&dir, &flag, WHY);
    fs::write(dir.join("brink.toml"), "[project]\ndialect = \"brink\"\n").unwrap();
    assert_refused(&dir, &["compile", "main.ink", "-o", "out.json"], WHY);
    fs::remove_dir_all(&dir).ok();
}

/// It used to write brink's own text format into the `.json` file.
#[test]
fn convert_does_not_write_json() {
    let dir = project("convert", &[("main.ink", "Hi.\n-> END\n")]);
    let args = ["convert", "main.ink", "-o", "out.json"];
    assert_refused(&dir, &args, "only `brink compile` can write ink JSON");
    fs::remove_dir_all(&dir).ok();
}
