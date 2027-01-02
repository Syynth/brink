//! `ProjectDb::copy`: a project to try a change on.

use brink_db::{AnalysisOptions, Dialect, ProjectDb};

/// A project in the folder `game`, with a library, an entry, an unused name that
/// is a problem, and a file that was there and isn't any more.
fn project() -> ProjectDb {
    let mut db = ProjectDb::new();
    db.set_library(vec![(
        "std/help.brink".to_owned(),
        "pub fn help(): int {\n  return 1;\n}\n".to_owned(),
    )]);
    db.set_native_root(Some("game".to_owned()));
    db.set_ink_root(Some("game".to_owned()));
    db.set_analysis_options(AnalysisOptions {
        dialect: Dialect::Brink,
        ..AnalysisOptions::default()
    });
    for (path, text) in [
        ("game/gone.brink", "flow gone() {\n  Gone. -> END\n}\n"),
        ("game/side.brink", "flow side() {\n  Side. -> END\n}\n"),
        ("game/main.brink", "flow main() {\n  -> nowhere\n}\n"),
    ] {
        db.set_file(path, text.to_owned());
    }
    db.remove_file("game/gone.brink");
    db.set_entry("game/main.brink");
    db
}

/// Everything that the project says about its files.
fn told(db: &ProjectDb) -> Vec<String> {
    let files = db.file_ids().map(|id| {
        let (path, text) = (db.file_path(id), db.source(id));
        let library = db.is_library_file(id);
        format!(
            "{id:?} {path:?} {library} {text:?} {:?}",
            db.diagnostics(id)
        )
    });
    let mut told: Vec<String> = files.collect();
    told.push(format!("{:?}", db.analysis().diagnostics));
    told.push(format!("{:?} {:?}", db.entry(), db.module_map()));
    told
}

#[test]
fn a_copy_says_the_same_about_the_same_files() {
    let db = project();
    let told_before = told(&db);
    assert!(told_before.iter().any(|file| file.contains("nowhere")));
    assert!(told_before.iter().any(|file| file.contains("std/help")));
    assert_eq!(told(&db.copy()), told_before);
}

#[test]
fn a_change_to_a_copy_leaves_the_project_alone() {
    let mut db = project();
    let told_before = told(&db);

    let mut copy = db.copy();
    let main = "flow main() {\n  -> END\n}\n";
    copy.set_file("game/main.brink", main.to_owned());
    copy.remove_file("game/side.brink");
    let back = "flow gone() {\n  Back. -> END\n}\n";
    copy.set_file("game/gone.brink", back.to_owned());
    assert_eq!(told(&db), told_before);

    // And the project goes on to say what the copy did, given the same changes.
    db.set_file("game/main.brink", main.to_owned());
    db.remove_file("game/side.brink");
    db.set_file("game/gone.brink", back.to_owned());
    assert_eq!(told(&db), told(&copy));
}
