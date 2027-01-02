//! Files that a story includes from outside its project's folder.

use super::EditorSession;
use serde_json::{Value, json};

const MAIN: &str = "INCLUDE ../shared/inn.ink\n-> inn\n== hall ==\nA hall.\n-> END\n";
const INN: &str = "== inn ==\nAn inn.\n-> hall\n";

fn session() -> EditorSession {
    let mut s = EditorSession::new();
    s.update_file("main.ink", MAIN);
    s.update_file("../shared/inn.ink", INN);
    s
}

fn parsed(json: &str) -> Value {
    serde_json::from_str(json).expect("valid JSON")
}

fn errors(s: &mut EditorSession) -> Vec<String> {
    let result = parsed(&s.compile_project("main.ink"));
    let all = result["warnings"].as_array().expect("a list");
    let messages = all.iter().map(|d| d["message"].as_str().expect("text"));
    messages.map(str::to_owned).collect()
}

#[test]
fn are_part_of_the_story_but_not_of_the_project() {
    let mut s = session();
    assert_eq!(errors(&mut s), Vec::<String>::new());
    let listed = json!([
        { "path": "../shared/inn.ink", "mounted": true },
        { "path": "main.ink", "mounted": false },
    ]);
    assert_eq!(parsed(&s.list_files()), listed);
    for file in parsed(&s.project_outline()).as_array().expect("a list") {
        let outside = file["path"] == "../shared/inn.ink";
        assert_eq!(file["mounted"], outside, "{file}");
    }
}

#[test]
fn cannot_be_edited() {
    let mut s = session();
    assert!(s.is_read_only("../shared/inn.ink"));
    assert!(!s.is_read_only("main.ink"));
    let doc = s.open_document("../shared/inn.ink");
    assert_eq!(s.update_document(doc, "changed"), "null");
    assert!(!s.apply_edits_document(doc, r#"[{"from":0,"to":1,"insert":"x"}]"#));
    assert_eq!(s.source_of("../shared/inn.ink"), Some(INN));
}

/// Otherwise half of the change would be made.
#[test]
fn stop_a_rename_that_would_change_them() {
    let s = session();
    let refused = parsed(&s.rename_symbol("main.ink", "hall", "", "lobby"));
    assert_eq!(refused["ok"], false, "{refused}");
    let why = refused["error"].as_str().expect("a reason");
    assert!(why.contains("`../shared/inn.ink`"), "{why}");

    // One that stays in the project goes on.
    let mut s = session();
    s.update_file("../shared/inn.ink", "== inn ==\nAn inn.\n-> END\n");
    let renamed = parsed(&s.rename_symbol("main.ink", "hall", "", "lobby"));
    assert_eq!(renamed["ok"], true, "{renamed}");
}

/// A host can give every file an absolute path.
#[test]
fn are_told_apart_by_the_projects_own_files() {
    let mut s = EditorSession::new();
    s.update_file("/story/main.ink", "Hi.\n");
    assert!(!s.is_read_only("/story/main.ink"));
    s.update_file("main.ink", "Hi.\n");
    assert!(s.is_read_only("/story/main.ink"));
}

#[test]
fn the_host_says_why_one_is_not_there() {
    let mut s = session();
    assert!(s.remove_file("../shared/inn.ink"));
    let missing = errors(&mut s).join("\n");
    assert!(missing.contains("no file `../shared/inn.ink`"), "{missing}");

    s.set_file_unavailable("../shared/inn.ink", Some("Allow it in Settings".to_owned()));
    let refused = errors(&mut s).join("\n");
    assert!(
        refused.contains("outside the project's folder"),
        "{refused}"
    );
    assert!(refused.contains("Allow it in Settings"), "{refused}");

    s.update_file("../shared/inn.ink", INN);
    assert_eq!(errors(&mut s), Vec::<String>::new());
}

#[test]
fn are_left_alone_by_fix_all() {
    let mut s = session();
    s.update_file("main.ink", &format!("~\n{MAIN}"));
    s.update_file("../shared/inn.ink", &format!("{INN}~\n"));
    let report = parsed(&s.fix_all("{}"));
    let files = report["files"].as_array().expect("a list");
    let changed: Vec<&Value> = files.iter().map(|file| &file["path"]).collect();
    assert_eq!(changed, ["main.ink"], "{report}");
}
