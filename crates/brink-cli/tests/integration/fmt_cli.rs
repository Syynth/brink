//! `brink fmt` lays out each file by the rules of its own language. It used to
//! read a `.brink` file as ink and write the result back over it (issue #3855).

use std::fs;
use std::io::Write as _;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};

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
fn each_file_is_formatted_in_its_own_language() {
    for (tag, name) in [("lower", "b.brink"), ("upper", "b.BRINK")] {
        let dir = project(tag, name);
        let out = fmt(&dir, &["a.ink", name]);
        assert!(out.status.success(), "{out:?}");
        assert_eq!(read(&dir, "a.ink"), "=== start ===\n    Hi.\n    ->  END\n");
        assert_eq!(read(&dir, name), "flow main() {\n    Hi.\n    -> END\n}\n");
        assert!(fmt(&dir, &["--check", "a.ink", name]).status.success());
    }
}

#[test]
fn a_brink_file_uses_the_projects_indent() {
    let dir = project("indent", "b.brink");
    fs::write(dir.join("brink.toml"), "[project]\nindent = 2\n").unwrap();
    assert!(fmt(&dir, &["b.brink"]).status.success());
    assert_eq!(read(&dir, "b.brink"), "flow main() {\n  Hi.\n  -> END\n}\n");
}

#[test]
fn a_brink_file_with_syntax_errors_is_left_alone_and_the_others_are_not() {
    let broken = "flow main() {\n      Hi.\n";
    let dir = project("broken", "b.brink");
    fs::write(dir.join("b.brink"), broken).unwrap();
    let out = fmt(&dir, &["b.brink", "a.ink"]);
    let said = String::from_utf8_lossy(&out.stderr) + String::from_utf8_lossy(&out.stdout);
    assert!(!out.status.success(), "{said}");
    assert!(said.contains("b.brink: left as it was"), "{said}");
    assert_eq!(read(&dir, "b.brink"), broken);
    assert_ne!(read(&dir, "a.ink"), UNFORMATTED_INK);
}

#[test]
fn stdin_is_formatted_as_ink() {
    let mut child = Command::new(env!("CARGO_BIN_EXE_brink"))
        .args(["fmt", "--stdin"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    stdin.write_all(b"===k===\nHi.\n-> END\n").unwrap();
    drop(stdin);
    let output = child.wait_with_output().unwrap();
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "=== k ===\n    Hi.\n    -> END\n"
    );
}
