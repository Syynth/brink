//! What `brink compile` says about a story that compiles but has a warning.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

/// A tag with a block over several lines in it (E205).
const STORY: &str = "Hi. #mood {true:\n  good\n  }\n-> END\n";

#[expect(clippy::unwrap_used, reason = "test fixture setup")]
fn story(tag: &str) -> PathBuf {
    let name = format!("brink-compile-warnings-{}-{tag}", std::process::id());
    let dir = std::env::temp_dir().join(name);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("main.ink"), STORY).unwrap();
    dir
}

#[expect(clippy::unwrap_used, reason = "test helper")]
fn brink(dir: &Path, args: &[&str], log: Option<&str>) -> Output {
    let mut brink = Command::new(env!("CARGO_BIN_EXE_brink"));
    brink.current_dir(dir).args(args).env_remove("RUST_LOG");
    brink.envs(log.map(|log| ("RUST_LOG", log)));
    let out = brink.output().unwrap();
    assert!(out.status.success(), "{args:?}: {out:?}");
    out
}

#[test]
fn a_compile_shows_warnings_beside_the_story_not_in_it() {
    let dir = story("shown");
    let out = brink(&dir, &["compile", "main.ink"], None);
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(
        said.contains("main.ink:") && said.contains("[E205]"),
        "{said}"
    );

    // What goes to stdout is the same file that `-o` writes.
    brink(&dir, &["compile", "main.ink", "-o", "main.inkt"], None);
    let file = std::fs::read_to_string(dir.join("main.inkt")).unwrap();
    assert_eq!(
        String::from_utf8_lossy(&out.stdout).trim_end(),
        file.trim_end()
    );

    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn rust_log_still_decides() {
    let dir = story("rust-log");
    let out = brink(&dir, &["compile", "main.ink"], Some("error"));
    assert!(out.stderr.is_empty(), "{out:?}");

    std::fs::remove_dir_all(&dir).ok();
}
