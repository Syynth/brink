//! Issue #3838: a story's files play their root content in one frame, so a
//! `~ temp` in one is visible in the root content of the others.

#![allow(clippy::expect_used)]

use std::sync::Arc;

use brink_analyzer::{AnalysisOptions, Dialect, TypePolicy};
use brink_db::ProjectDb;

fn project(files: &[(&str, &str)]) -> ProjectDb {
    let mut db = ProjectDb::new();
    for (path, source) in files {
        db.set_file(path, (*source).to_owned());
    }
    db
}

/// Every file's name and type errors, as `path:start CODE`.
fn errors(db: &ProjectDb) -> Vec<String> {
    let mut out: Vec<_> = db
        .file_ids()
        .flat_map(|file| db.diagnostics(file).expect("known file"))
        .filter(|d| ["E025", "E065", "E066"].contains(&d.code.as_str()))
        .map(|d| {
            let path = db.file_path(d.file).expect("known file");
            format!("{path}:{} {}", u32::from(d.range.start()), d.code.as_str())
        })
        .collect();
    out.sort();
    out
}

#[test]
fn a_root_temp_is_visible_in_the_files_of_its_story() {
    let files = [
        ("main.ink", "~ temp x = 1\nINCLUDE one.ink\n{y}\n-> END\n"),
        ("one.ink", "{x}\nINCLUDE two.ink\n"),
        ("two.ink", "~ temp y = 2\n{x}\n"),
        ("other.ink", "{x}\n"),
    ];
    let mut db = project(&files);
    assert_eq!(errors(&db), ["other.ink:1 E025"], "no entry file");
    db.set_entry("main.ink");
    assert_eq!(errors(&db), ["other.ink:1 E025"], "main.ink is the entry");

    let main = db.file_id("main.ink").expect("known file");
    let one = db.file_id("one.ink").expect("known file");
    let two = db.file_id("two.ink").expect("known file");
    let analysis = db.analysis_for_members(&[main, one, two]);
    assert!(
        analysis.diagnostics.is_empty(),
        "{:?}",
        analysis.diagnostics
    );
}

/// `other.ink` includes the file too, but it isn't in the story.
#[test]
fn only_the_storys_own_files_count() {
    let mut db = project(&[
        ("main.ink", "INCLUDE one.ink\n-> END\n"),
        ("one.ink", "{x}\n"),
        ("other.ink", "~ temp x = 1\nINCLUDE one.ink\n-> END\n"),
    ]);
    db.set_entry("main.ink");
    assert_eq!(errors(&db), ["one.ink:1 E025"]);
    db.set_entry("other.ink");
    assert_eq!(errors(&db), Vec::<String>::new());
}

#[test]
fn a_temp_in_a_knot_or_a_block_stays_there() {
    let mut db = project(&[
        (
            "main.ink",
            "INCLUDE one.ink\n{a}\n{b}\n-> k\n=== k ===\n~ temp b = 1\n-> END\n",
        ),
        ("one.ink", "~ {\n  temp a = 1\n}\n"),
    ]);
    db.set_entry("main.ink");
    db.set_analysis_options(AnalysisOptions {
        dialect: Dialect::Brink,
        types: Some(TypePolicy::Gradual),
        ..AnalysisOptions::default()
    });
    assert_eq!(errors(&db), ["main.ink:17 E025", "main.ink:21 E025"]);
}

/// Under strict types the uses in all files count, and a conflict is reported
/// once, at the temp.
#[test]
fn the_files_agree_on_the_type() {
    let check = |main: &str, one: &str| {
        let mut db = project(&[("main.ink", main), ("one.ink", one)]);
        db.set_entry("main.ink");
        db.set_analysis_options(AnalysisOptions {
            dialect: Dialect::Brink,
            types: Some(TypePolicy::Strict),
            ..AnalysisOptions::default()
        });
        errors(&db)
    };
    let main = "~ temp x = 1\nINCLUDE one.ink\n-> END\n";
    assert_eq!(check(main, "~ x = 2\n{x}\n"), Vec::<String>::new());
    assert_eq!(check(main, "{x}\n"), Vec::<String>::new());
    assert_eq!(check(main, "~ x = \"s\"\n"), ["main.ink:7 E066"]);
    assert_eq!(check(main, "~ x = \"s\"\n~ x = 2\n"), ["main.ink:7 E066"]);
}

#[test]
fn an_edit_to_a_files_text_leaves_the_others_resolved() {
    let mut db = project(&[
        ("main.ink", "~ temp x = 1\nINCLUDE one.ink\n{y}\n-> END\n"),
        ("one.ink", "~ temp y = 2\nHello {x}.\n"),
    ]);
    db.set_entry("main.ink");
    let main = db.file_id("main.ink").expect("known file");
    let resolved = |db: &ProjectDb| db.resolve(main).expect("known file").0;

    let before = resolved(&db);
    db.set_file("one.ink", "Bye, bye {x}.\n~ temp y = 3\n".to_owned());
    assert!(Arc::ptr_eq(&before, &resolved(&db)));
    db.set_file("one.ink", "Bye {x}.\n".to_owned());
    assert_eq!(errors(&db), ["main.ink:30 E025"]);
}
