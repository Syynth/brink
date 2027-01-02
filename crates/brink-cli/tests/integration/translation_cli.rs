//! `brink compile-locale` and `brink regenerate-xliff` with a file that a
//! translation tool has changed.

use std::path::{Path, PathBuf};
use std::process::Command;

const SOURCE: &str = "<source>The lantern gutters.</source>";

/// A folder with a story, and its translation with `change` applied to it.
#[expect(clippy::unwrap_used, reason = "test fixture setup")]
fn translated(tag: &str, change: impl Fn(String) -> String) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("brink-translation-{}-{tag}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("s.ink"), "The lantern gutters.\n-> END\n").unwrap();
    brink(&dir, &["compile", "s.ink", "-o", "s.inkb"]);
    let export = ["--src-lang", "en", "--trg-lang", "fr", "-o", "s.xlf"];
    brink(&dir, &[&["export-xliff", "s.inkb"][..], &export].concat());
    let xlf = std::fs::read_to_string(dir.join("s.xlf")).unwrap();
    assert!(xlf.contains(SOURCE), "{xlf}");
    let xlf = xlf.replace("<xliff ", r#"<xliff xmlns:x="urn:x" "#);
    std::fs::write(dir.join("s.xlf"), change(xlf)).unwrap();
    dir
}

/// Runs `brink` and returns what it writes to stderr.
#[expect(clippy::unwrap_used, reason = "test helper")]
fn brink(dir: &Path, args: &[&str]) -> String {
    let mut brink = Command::new(env!("CARGO_BIN_EXE_brink"));
    let out = brink
        .current_dir(dir)
        .args(args)
        .env_remove("RUST_LOG")
        .output()
        .unwrap();
    assert!(out.status.success(), "{args:?}: {out:?}");
    String::from_utf8_lossy(&out.stderr).into_owned()
}

/// What `compile-locale` and `regenerate-xliff` say.
fn both(dir: &Path) -> [String; 2] {
    let base = ["--base", "s.inkb"];
    let compile = ["--xliff", "s.xlf", "--locale", "fr", "-o", "s.inkl"];
    let regenerate = ["--existing", "s.xlf", "-o", "new.xlf"];
    [
        brink(dir, &[&["compile-locale"][..], &base, &compile].concat()),
        brink(
            dir,
            &[&["regenerate-xliff"][..], &base, &regenerate].concat(),
        ),
    ]
}

/// Issue #2943.
#[test]
fn a_tag_that_is_left_out_is_a_warning() {
    let target = r#"<target>La lanterne<x:nbsp code="A0"/>vacille.</target>"#;
    let dir = translated("tag", |xlf| {
        xlf.replace(SOURCE, &format!("{SOURCE}{target}"))
    });
    for said in both(&dir) {
        assert!(said.contains("WARN"), "{said}");
        assert_eq!(said.matches(r#"<x:nbsp code="A0"/>"#).count(), 1, "{said}");
    }
    std::fs::remove_dir_all(&dir).ok();

    let target = "<target>La lanterne vacille.</target>";
    let dir = translated("plain", |xlf| {
        xlf.replace(SOURCE, &format!("{SOURCE}{target}"))
    });
    for said in both(&dir) {
        assert!(!said.contains("WARN"), "{said}");
    }
    std::fs::remove_dir_all(&dir).ok();
}
