//! When the library's files are in a project (`ProjectDb::set_library`, #3865).

use brink_db::ProjectDb;

const LIBRARY: &str = "std/cues.brink";

fn db() -> ProjectDb {
    let mut db = ProjectDb::new();
    db.set_library(vec![(
        LIBRARY.to_owned(),
        "struct Cue {\n  speaker: string\n}\n".to_owned(),
    )]);
    db
}

fn has_library(db: &ProjectDb) -> bool {
    let ids: Vec<_> = db.library_file_ids().collect();
    assert_eq!(
        db.file_id(LIBRARY).into_iter().collect::<Vec<_>>(),
        ids,
        "the one library file is listed exactly when it is in the project"
    );
    !ids.is_empty()
}

#[test]
fn an_ink_project_has_no_library_files() {
    let mut db = db();
    assert!(!has_library(&db));
    db.set_file("main.ink", "Hello.\n-> END\n".to_owned());
    assert!(!has_library(&db));
}

#[test]
fn library_files_come_and_go_with_the_authors_brink_files() {
    let mut db = db();
    db.set_file("main.ink", String::new());
    db.set_file("a.brink", String::new());
    assert!(has_library(&db));

    db.set_file("b.brink", String::new());
    db.remove_file("a.brink");
    assert!(has_library(&db));

    db.remove_file("b.brink");
    assert!(!has_library(&db));

    db.set_file("a.brink", String::new());
    assert!(has_library(&db));
}

#[test]
fn an_authors_file_replaces_the_library_file_at_its_path() {
    let mut db = db();
    db.set_file("main.brink", String::new());
    let id = db.file_id(LIBRARY).expect("mounted");
    assert!(db.is_library_file(id));

    db.set_file(LIBRARY, "// mine\n".to_owned());
    assert_eq!(db.source(id), Some("// mine\n"));
    assert!(!db.is_library_file(id));

    db.remove_file(LIBRARY);
    assert!(has_library(&db), "the library's own copy comes back");
}

#[test]
fn a_new_library_replaces_the_old_one_but_not_the_authors_files() {
    let mut db = db();
    db.set_file("main.brink", String::new());
    db.set_library(vec![("lib/other.brink".to_owned(), String::new())]);
    assert_eq!(db.file_id(LIBRARY), None);
    assert!(db.file_id("lib/other.brink").is_some());

    db.set_file("lib/other.brink", "// mine\n".to_owned());
    db.set_library(Vec::new());
    assert!(db.file_id("lib/other.brink").is_some());
}

/// The bug behind the rule: the names in a library file an ink project can't
/// use still collided with the project's own.
#[test]
fn an_ink_project_can_use_a_name_the_library_has() {
    let mut db = db();
    db.set_analysis_options(brink_analyzer::AnalysisOptions {
        dialect: brink_analyzer::Dialect::Brink,
        ..Default::default()
    });
    let id = db.set_file(
        "story.ink",
        "STRUCT Cue = #{\n  who: string,\n}\nHello.\n-> END\n".to_owned(),
    );
    assert_eq!(db.analysis().diagnostics, &[][..]);
    assert_eq!(db.diagnostics(id), Some(&[][..]));
}
