//! Issue #3837: `INCLUDE` paths start at the folder of the story's main file,
//! whichever file they are in.

#![allow(clippy::expect_used)]

use brink_db::ProjectDb;

fn project(files: &[(&str, &str)]) -> ProjectDb {
    let mut db = ProjectDb::new();
    for (path, source) in files {
        db.set_file(path, (*source).to_owned());
    }
    db
}

/// The files that `path` includes, however deep, and itself, sorted.
fn story(db: &ProjectDb, path: &str) -> Vec<String> {
    let id = db.file_id(path).expect("known file");
    let files = db.reachable_from(id).into_iter();
    let mut paths: Vec<_> = files
        .map(|file| db.file_path(file).expect("known file").to_owned())
        .collect();
    paths.sort();
    paths
}

fn main_of<'db>(db: &'db ProjectDb, path: &str) -> &'db str {
    let id = db.file_id(path).expect("known file");
    db.main_path(id).expect("known file")
}

#[test]
fn a_path_starts_at_the_main_files_folder() {
    let mut db = project(&[
        (
            "story/main.ink",
            "INCLUDE scenes/one.ink\nINCLUDE ../lib/x.ink\n-> END\n",
        ),
        (
            "story/scenes/one.ink",
            "INCLUDE scenes/two.ink\nINCLUDE two.ink\n",
        ),
        ("story/scenes/two.ink", "INCLUDE ../lib/y.ink\n"),
        ("story/two.ink", "VAR two = 2\n"),
        ("lib/x.ink", "VAR x = 1\n"),
        ("lib/y.ink", "VAR y = 1\n"),
    ]);
    let all = [
        "lib/x.ink",
        "lib/y.ink",
        "story/main.ink",
        "story/scenes/one.ink",
        "story/scenes/two.ink",
        "story/two.ink",
    ];
    assert_eq!(story(&db, "story/main.ink"), all, "no entry file");
    db.set_entry("story/main.ink");
    assert_eq!(story(&db, "story/main.ink"), all, "with one");
    assert!(
        all.iter()
            .all(|path| main_of(&db, path) == "story/main.ink")
    );

    let one = db.file_id("story/scenes/one.ink").expect("known file");
    let missing = db.resolve_include(one, "../new.ink");
    assert_eq!(missing.as_deref(), Some("new.ink"));
}

#[test]
fn the_entry_file_decides_for_a_shared_file() {
    let mut db = project(&[
        ("a/main.ink", "INCLUDE ../lib/x.ink\n-> END\n"),
        ("b/main.ink", "INCLUDE ../lib/x.ink\n-> END\n"),
        ("lib/x.ink", "INCLUDE y.ink\n"),
        ("a/y.ink", "VAR y = 1\n"),
        ("b/y.ink", "VAR y = 2\n"),
    ]);
    let in_a = ["a/main.ink", "a/y.ink", "lib/x.ink"];
    let in_b = ["b/main.ink", "b/y.ink", "lib/x.ink"];
    assert_eq!(
        story(&db, "a/main.ink"),
        in_a,
        "the first main file by path"
    );
    db.set_entry("b/main.ink");
    assert_eq!(story(&db, "b/main.ink"), in_b);
    db.set_entry("a/main.ink");
    assert_eq!(story(&db, "a/main.ink"), in_a);
}

#[test]
fn a_file_without_a_main_file_is_its_own() {
    let mut db = project(&[
        ("sub/a.ink", "INCLUDE b.ink\n"),
        ("sub/b.ink", "VAR b = 1\n"),
    ]);
    assert_eq!(story(&db, "sub/a.ink"), ["sub/a.ink", "sub/b.ink"]);

    db.set_file("main.ink", "INCLUDE sub/a.ink\n-> END\n".to_owned());
    assert_eq!(story(&db, "main.ink"), ["main.ink", "sub/a.ink"]);
    assert_eq!(main_of(&db, "sub/a.ink"), "main.ink");
    assert_eq!(main_of(&db, "sub/b.ink"), "sub/b.ink");

    db.remove_file("main.ink");
    assert_eq!(story(&db, "sub/a.ink"), ["sub/a.ink", "sub/b.ink"]);
}

/// They all count as one story, that of the first by path.
#[test]
fn files_can_include_each_other_in_a_circle() {
    let db = project(&[
        ("sub/b.ink", "INCLUDE a.ink\n"),
        ("sub/a.ink", "INCLUDE b.ink\nINCLUDE c.ink\n"),
        ("sub/c.ink", "VAR c = 1\n"),
        ("other.ink", "-> END\n"),
    ]);
    for path in ["sub/a.ink", "sub/b.ink", "sub/c.ink"] {
        assert_eq!(main_of(&db, path), "sub/a.ink");
    }
    assert_eq!(main_of(&db, "other.ink"), "other.ink");
}
