//! Every command opens a project in the same way, wherever it is run from.

#![expect(clippy::expect_used, reason = "fixture helpers of tests")]

use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};

/// A project in a folder of its own, which goes away with this.
struct Folder(PathBuf);

impl Folder {
    fn new(name: &str, files: &[(&str, &str)]) -> Self {
        let dir = format!("brink-one-project-{}-{name}", std::process::id());
        let dir = std::env::temp_dir().join(dir);
        let _ = fs::remove_dir_all(&dir);
        let folder = Self(dir);
        for (path, text) in files {
            folder.write(path, text);
        }
        folder
    }

    fn write(&self, path: &str, text: &str) {
        let path = self.0.join(path);
        fs::create_dir_all(path.parent().expect("parent")).expect("folder");
        fs::write(path, text).expect("file");
    }

    fn run(&self, program: &str, from: &str, args: &[&str]) -> Output {
        let mut command = Command::new(program);
        let output = command.current_dir(self.0.join(from)).args(args).output();
        output.expect("runs")
    }

    /// What `brink` prints, which has to be a success.
    fn brink(&self, from: &str, args: &[&str]) -> String {
        let out = self.run(env!("CARGO_BIN_EXE_brink"), from, args);
        assert!(out.status.success(), "{args:?}: {}", all_of(&out));
        String::from_utf8(out.stdout).expect("text")
    }

    /// What `brink` prints, which has to be a failure.
    fn refused(&self, from: &str, args: &[&str]) -> String {
        let out = self.run(env!("CARGO_BIN_EXE_brink"), from, args);
        assert!(!out.status.success(), "{args:?}: {}", all_of(&out));
        all_of(&out)
    }

    fn git(&self, args: &[&str]) {
        let config = ["-c", "user.name=t", "-c", "user.email=t@example.com"];
        let args = [&config[..], args].concat();
        let out = self.run("git", ".", &args);
        assert!(out.status.success(), "{args:?}: {}", all_of(&out));
    }

    fn commit(&self) {
        self.git(&["init", "-q"]);
        self.git(&["add", "-A"]);
        self.git(&["-c", "commit.gpgsign=false", "commit", "-q", "-m", "one"]);
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn all_of(out: &Output) -> String {
    String::from_utf8_lossy(&[&out.stdout[..], &out.stderr[..]].concat()).into_owned()
}

/// The `[E123]` codes in some output, sorted.
fn codes(output: &str) -> Vec<String> {
    let parts = output.split('[').filter_map(|part| part.split_once(']'));
    let mut codes: Vec<String> = parts
        .map(|(code, _)| code)
        .filter(|code| code.len() == 4 && code.starts_with('E'))
        .map(str::to_owned)
        .collect();
    codes.sort();
    codes
}

#[test]
fn compile_and_check_find_the_same_problems() {
    let projects: [(&str, &[(&str, &str)]); 7] = [
        ("unknown-divert", &[("main.ink", "-> nowhere\n")]),
        (
            "missing-include",
            &[("main.ink", "INCLUDE gone.ink\nHi.\n")],
        ),
        ("outside", &[("main.ink", "INCLUDE ../other.ink\nHi.\n")]),
        (
            "lints",
            &[
                ("main.ink", "VAR a = 1\n=== k\nHi.\n-> nowhere\n"),
                ("brink.toml", "[lints]\ndeny-warnings = true\n"),
            ],
        ),
        (
            "extension-syntax",
            &[
                ("main.ink", "VAR xs = #[1, 2]\n{xs[0]}\n"),
                ("brink.toml", "[project]\ndialect = \"strict-ink\"\n"),
            ],
        ),
        (
            "no-brink-toml",
            &[
                (
                    "main.brink",
                    "use story::other::other;\nflow main() {\n  Hi. -> other\n}\n",
                ),
                ("other.brink", "pub flow other() {\n  Hi. -> END\n}\n"),
            ],
        ),
        (
            "sibling",
            &[
                ("main.brink", "flow main() {\n  Hi. -> END\n}\n"),
                ("other.brink", "flow other() {\n  Hi. -> nowhere\n}\n"),
                ("brink.toml", ""),
            ],
        ),
    ];
    for (name, files) in projects {
        let folder = Folder::new(name, files);
        let main = files[0].0;
        let compile = folder.refused(".", &["compile", main]);
        let check = folder.refused(".", &["ide", "check", "-e", main]);
        assert_ne!(codes(&compile), [""; 0], "{name}: {compile}");
        assert_eq!(
            codes(&compile),
            codes(&check),
            "{name}:\n{compile}\n{check}"
        );
    }
}

/// Errors in the settings stop both, with the same words.
#[test]
fn settings_that_do_not_work_stop_every_command() {
    let files = [("main.ink", "Hi.\n"), ("brink.toml", "[project\n")];
    let folder = Folder::new("broken-settings", &files);
    for args in [
        &["compile", "main.ink"][..],
        &["ide", "check", "-e", "main.ink"],
        &["fix", "main.ink", "--dry-run"],
    ] {
        let error = folder.refused(".", args);
        assert!(error.contains("brink.toml"), "{args:?}: {error}");
    }
}

#[test]
fn paths_are_from_the_folder_the_command_runs_in() {
    let files = [
        ("game/brink.toml", ""),
        ("game/main.ink", "INCLUDE rooms/inn.ink\n-> inn\n"),
        ("game/rooms/inn.ink", "=== inn\nHi.\n-> END\n"),
    ];
    let folder = Folder::new("paths", &files);
    let places = [
        (".", "game/main.ink", "game/rooms/inn.ink"),
        ("game", "main.ink", "rooms/inn.ink"),
        ("game/rooms", "../main.ink", "inn.ink"),
    ];
    for (from, main, inn) in places {
        let found = folder.brink(from, &["ide", "def", "inn", "-e", main]);
        let at = format!("{inn}:1:5");
        assert!(found.contains(&format!(" {at}")), "{from}: {found}");
        let found = folder.brink(from, &["ide", "hover", "--at", &at, "-e", main]);
        assert!(found.contains("inn"), "{from}: {found}");
    }
    let rename = ["ide", "rename", "inn", "--to", "tavern", "--write", "-e"];
    folder.brink("game/rooms", &[&rename[..], &["../main.ink"]].concat());
    let text = fs::read_to_string(folder.0.join("game/rooms/inn.ink")).expect("file");
    assert!(text.starts_with("=== tavern"), "{text}");
}

/// `brink fix` writes the real files too (#3456).
#[test]
fn fix_writes_to_the_folder_of_the_project() {
    let files = [
        ("game/brink.toml", ""),
        ("game/main.ink", "INCLUDE rooms/inn.ink\n-> inn\n"),
        ("game/rooms/inn.ink", "=== inn\nHi.\n~\n-> END\n"),
    ];
    let folder = Folder::new("fix", &files);
    let report = folder.brink("game/rooms", &["fix", "../main.ink"]);
    assert!(report.contains("[E014] inn.ink"), "{report}");
    let text = fs::read_to_string(folder.0.join("game/rooms/inn.ink")).expect("file");
    assert!(!text.contains('~'), "{text}");
}

#[test]
fn a_file_cannot_be_moved_out_of_the_project() {
    let files = [
        ("game/brink.toml", ""),
        ("game/main.ink", "INCLUDE inn.ink\n-> inn\n"),
        ("game/inn.ink", "=== inn\nHi.\n-> END\n"),
    ];
    let folder = Folder::new("move-out", &files);
    let to = |new| {
        [
            "ide",
            "move-file",
            "inn.ink",
            new,
            "--write",
            "-e",
            "main.ink",
        ]
    };
    let error = folder.refused("game", &to("../inn.ink"));
    assert!(error.contains("outside the project's folder"), "{error}");
    folder.brink("game", &to("rooms/inn.ink"));
    let main = fs::read_to_string(folder.0.join("game/main.ink")).expect("file");
    assert!(main.contains("INCLUDE rooms/inn.ink"), "{main}");
}

/// The other side of a comparison with a git revision is the project as it was
/// then (#1224), wherever in the repository it is and the command is run.
#[test]
fn effects_diff_reads_the_whole_project_from_the_revision() {
    let silent = "pub flow spend() {\n  Spent. -> END\n}\n";
    let files = [
        ("game/brink.toml", ""),
        ("game/main.brink", "flow main() {\n  Hi. -> END\n}\n"),
        ("game/shop.brink", silent),
    ];
    let folder = Folder::new("revision", &files);
    folder.commit();
    folder.write(
        "game/shop.brink",
        "var gold = 1\n\npub flow spend() {\n  Spent {gold}. -> END\n}\n",
    );
    folder.write("game/new.brink", "flow new() {\n  Hi. -> END\n}\n");
    for (from, main) in [(".", "game/main.brink"), ("game", "main.brink")] {
        let args = ["ide", "effects-diff", "--rev", "HEAD", "-e", main];
        let diff = folder.brink(from, &args);
        assert!(diff.contains("spend"), "{from}: {diff}");
        assert!(diff.contains("new"), "{from}: {diff}");
        assert!(!diff.contains("main"), "{from}: {diff}");
    }
}

/// Settings aren't compared: both sides have the current ones (#1393).
#[test]
fn effects_diff_follows_includes_in_the_revision() {
    let files = [
        ("main.ink", "INCLUDE shop.ink\n-> shop\n"),
        ("shop.ink", "VAR gold = 1\n=== shop\n{gold}\n-> END\n"),
    ];
    let folder = Folder::new("revision-ink", &files);
    folder.commit();
    folder.write("main.ink", "VAR gold = 1\n-> shop\n=== shop\nHi.\n-> END\n");
    fs::remove_file(folder.0.join("shop.ink")).expect("removed");
    let args = ["ide", "effects-diff", "--rev", "HEAD", "-e", "main.ink"];
    let diff = folder.brink(".", &args);
    assert!(diff.contains("shop"), "{diff}");
    assert!(diff.contains("gold"), "{diff}");
}

#[test]
fn a_revision_needs_a_repository() {
    let folder = Folder::new("no-repository", &[("main.ink", "Hi.\n")]);
    let args = ["ide", "effects-diff", "--rev", "HEAD", "-e", "main.ink"];
    let error = folder.refused(".", &args);
    assert!(error.contains("not a git repository"), "{error}");
}

/// A folder with its own `brink.toml` is another project.
#[test]
fn an_inner_project_is_not_part_of_the_outer_one() {
    let files = [
        ("brink.toml", ""),
        ("main.brink", "flow main() {\n  Hi. -> END\n}\n"),
        ("demo/brink.toml", ""),
        (
            "demo/broken.brink",
            "flow broken() {\n  Hi. -> nowhere\n}\n",
        ),
    ];
    let folder = Folder::new("inner", &files);
    folder.brink(".", &["compile", "main.brink"]);
    folder.refused(".", &["compile", "demo/broken.brink"]);
}
