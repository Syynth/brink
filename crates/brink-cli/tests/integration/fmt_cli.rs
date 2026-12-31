//! `brink fmt` formats `.ink` files only. The formatter reads its input as
//! ink, so it used to damage a `.brink` file (#3855).

use std::fs;
use std::io::Write as _;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};

const NATIVE: &str = "flow main() {\n    Hi.\n  -> END\n}\n";
const INK: &str = "===k===\nHi.\n-> END\n";

/// A new folder with these files.
#[expect(clippy::unwrap_used, reason = "test fixture setup")]
fn folder(tag: &str, files: &[(&str, &str)]) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("brink-fmt-cli-{}-{tag}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    for (name, text) in files {
        fs::write(dir.join(name), text).unwrap();
    }
    dir
}

#[expect(clippy::unwrap_used, reason = "test helper")]
fn fmt(dir: &PathBuf, args: &[&str]) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_brink"));
    command.arg("fmt").args(args).current_dir(dir);
    command.output().unwrap()
}

#[test]
fn a_brink_file_is_refused_and_left_alone() {
    for name in ["story.brink", "STORY.BRINK"] {
        for args in [vec![name], vec!["--check", name]] {
            let dir = folder("native", &[(name, NATIVE)]);
            let output = fmt(&dir, &args);
            // The command's log goes to stdout.
            let log = String::from_utf8_lossy(&output.stdout);
            assert!(!output.status.success(), "{args:?}: {log}");
            assert!(log.contains(name), "{args:?}: {log}");
            assert_eq!(fs::read_to_string(dir.join(name)).unwrap(), NATIVE);
            fs::remove_dir_all(&dir).unwrap();
        }
    }
}

/// Nothing is written if one of the files is refused.
#[test]
fn a_brink_file_among_ink_files() {
    let dir = folder("mixed", &[("a.ink", INK), ("b.brink", NATIVE)]);
    let output = fmt(&dir, &["a.ink", "b.brink"]);
    assert!(!output.status.success());
    assert_eq!(fs::read_to_string(dir.join("a.ink")).unwrap(), INK);
    assert_eq!(fs::read_to_string(dir.join("b.brink")).unwrap(), NATIVE);
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn an_ink_file_is_formatted() {
    let dir = folder("ink", &[("a.ink", INK)]);
    let output = fmt(&dir, &["a.ink"]);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stderr}");
    let formatted = fs::read_to_string(dir.join("a.ink")).unwrap();
    assert!(formatted.starts_with("=== k ==="), "{formatted}");

    let mut child = Command::new(env!("CARGO_BIN_EXE_brink"))
        .args(["fmt", "--stdin"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(INK.as_bytes())
        .unwrap();
    let output = child.wait_with_output().unwrap();
    assert_eq!(String::from_utf8_lossy(&output.stdout), formatted);
    fs::remove_dir_all(&dir).unwrap();
}
