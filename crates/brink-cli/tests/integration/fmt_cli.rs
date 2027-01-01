//! `brink fmt` only knows ink. It used to read a `.brink` file as ink and write
//! the result back over it (issue #3855).

use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};

const NATIVE: &str = "flow main() {\n    Hi.\n  -> END\n}\n";
const UNFORMATTED_INK: &str = "===  start\nHi.\n->  END\n";

/// A fresh directory holding `a.ink` and the native file `name`.
#[expect(clippy::unwrap_used, reason = "test fixture setup")]
fn project(tag: &str, name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("brink-fmt-cli-{}-{tag}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("a.ink"), UNFORMATTED_INK).unwrap();
    fs::write(dir.join(name), NATIVE).unwrap();
    dir
}

#[expect(clippy::unwrap_used, reason = "test fixture setup")]
fn fmt(dir: &PathBuf, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_brink"))
        .arg("fmt")
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap()
}

#[expect(clippy::unwrap_used, reason = "test fixture")]
fn read(dir: &std::path::Path, name: &str) -> String {
    fs::read_to_string(dir.join(name)).unwrap()
}

#[test]
fn a_brink_file_is_refused_and_no_file_is_changed() {
    for (tag, name) in [("lower", "b.brink"), ("upper", "b.BRINK")] {
        let dir = project(tag, name);
        let out = fmt(&dir, &["a.ink", name]);
        let said = String::from_utf8_lossy(&out.stderr) + String::from_utf8_lossy(&out.stdout);
        assert!(!out.status.success(), "{said}");
        assert!(said.contains(name), "the message names the file: {said}");
        assert_eq!(read(&dir, name), NATIVE);
        assert_eq!(read(&dir, "a.ink"), UNFORMATTED_INK);
    }
}

#[test]
fn check_refuses_a_brink_file_too() {
    let dir = project("check", "b.brink");
    let out = fmt(&dir, &["--check", "b.brink"]);
    let said = String::from_utf8_lossy(&out.stderr) + String::from_utf8_lossy(&out.stdout);
    assert!(!out.status.success(), "{said}");
    assert!(said.contains("only format .ink files"), "{said}");
}

#[test]
fn an_ink_file_is_still_formatted() {
    let dir = project("ink", "b.brink");
    let out = fmt(&dir, &["a.ink"]);
    assert!(out.status.success());
    assert_ne!(read(&dir, "a.ink"), UNFORMATTED_INK);
}
