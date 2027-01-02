//! What a `LiveProject` does, one thing at a time. That edits and a fresh start
//! agree is `live_project_edits`'s subject.

use std::collections::{BTreeMap, BTreeSet};

use brink_db::{Blocked, Change, Dialect, Found, LiveProject};
use brink_environment::{Environment, OptionOverrides};
use brink_ir::{DiagnosticCode, Severity};

fn write(path: &str, text: &str) -> Change {
    Change::OnDisk {
        path: path.to_owned(),
        found: Found::Text(text.to_owned()),
    }
}

fn edit(path: &str, text: &str) -> Change {
    Change::Edited {
        path: path.to_owned(),
        text: text.to_owned(),
    }
}

fn save(path: &str, text: &str) -> Change {
    Change::Saved {
        path: path.to_owned(),
        text: text.to_owned(),
    }
}

fn delete(path: &str) -> Change {
    Change::OnDisk {
        path: path.to_owned(),
        found: Found::Missing,
    }
}

fn close(path: &str) -> Change {
    Change::Closed {
        path: path.to_owned(),
    }
}

/// Answer for every file the project needs. Nothing outside its folder is
/// allowed.
fn load(project: &mut LiveProject, files: &[(&str, &str)]) {
    let files: BTreeMap<&str, &str> = files.iter().copied().collect();
    project.load(|path| match files.get(path) {
        Some(text) => Found::Text((*text).to_owned()),
        None if path.starts_with("..") => {
            Found::NotAllowed("Add `--allow-include ../shared`".to_owned())
        }
        None => Found::Missing,
    });
}

fn open(files: &[(&str, &str)]) -> LiveProject {
    let mut project = LiveProject::new();
    load(&mut project, files);
    project
}

fn needed(project: &LiveProject) -> Vec<&str> {
    project.needed_files().collect()
}

fn unsaved(project: &LiveProject) -> Vec<&str> {
    project.unsaved_files().collect()
}

fn conflicts(project: &LiveProject) -> Vec<&str> {
    project.conflicts().collect()
}

/// The errors in a file: their codes, where they are and the message.
fn errors(project: &LiveProject, path: &str) -> Vec<(DiagnosticCode, String, String)> {
    let text = project.text(path).unwrap_or_default();
    let found = project.diagnostics(path).into_iter();
    found
        .map(|problem| {
            let d = problem.diagnostic;
            (d.code, text[d.range].to_owned(), d.message)
        })
        .collect()
}

fn plays(project: &LiveProject) -> bool {
    project
        .compile()
        .is_ok_and(|product| product.story.is_some())
}

const NONE: [&str; 0] = [];
const CONFIG: &str = "[project]\nentry = \"main.ink\"\n";
const MAIN: &str = "Hello.\n-> END\n";

// ── Loading ──────────────────────────────────────────────────────────

#[test]
fn a_project_says_which_files_it_needs() {
    let mut project = LiveProject::new();
    assert_eq!(needed(&project), ["brink.toml"]);

    let config = "[project]\nentry = \"./main.ink\"\n\n[host]\nmanifest = \"host.json\"\n";
    project.apply([write("brink.toml", config)]);
    let from_config = needed(&project);
    assert!(from_config.contains(&"main.ink"), "{from_config:?}");
    assert!(from_config.contains(&"host.json"), "{from_config:?}");

    project.apply([write("brink.toml", "dialogue = \"lines.json\"\n")]);
    assert_eq!(needed(&project), ["lines.json"]);

    project.apply([write("brink.toml", CONFIG)]);
    assert_eq!(needed(&project), ["main.ink"]);
    assert!(matches!(
        project.compile(),
        Err(Blocked::NeedsFiles(files)) if files == ["main.ink"]
    ));

    project.apply([write("main.ink", "INCLUDE rooms/hall.ink\n-> hall\n")]);
    assert_eq!(needed(&project), ["rooms/hall.ink"]);
    // Paths start at the folder of the main file.
    let hall = "INCLUDE rooms/attic.ink\n=== hall ===\nDust.\n-> END\n";
    project.apply([write("rooms/hall.ink", hall)]);
    assert_eq!(needed(&project), ["rooms/attic.ink"]);
    project.apply([write("rooms/attic.ink", "VAR bats = 3\n")]);
    assert_eq!(needed(&project), NONE);
    assert!(plays(&project));

    let all: Vec<&str> = project.referenced_files().collect();
    let expected = [
        "brink.toml",
        "main.ink",
        "rooms/attic.ink",
        "rooms/hall.ink",
    ];
    assert_eq!(all, expected);
}

#[test]
fn a_story_without_a_brink_toml_needs_its_main_file_named() {
    let mut project = open(&[]);
    project.apply([write("main.ink", MAIN)]);
    assert!(matches!(project.compile(), Err(Blocked::NoMainFile)));

    project.apply([Change::MainFile(Some("main.ink".to_owned()))]);
    assert!(plays(&project));
}

#[test]
fn the_program_can_choose_another_main_file() {
    let files = [("brink.toml", CONFIG), ("main.ink", MAIN)];
    let mut project = open(&files);
    project.apply([
        write("test.ink", "A test.\n-> END\n"),
        Change::MainFile(Some("test.ink".to_owned())),
    ]);
    assert_eq!(project.main_file().as_deref(), Some("test.ink"));
    project.apply([Change::MainFile(None)]);
    assert_eq!(project.main_file().as_deref(), Some("main.ink"));
}

// ── Saved and unsaved ────────────────────────────────────────────────

#[test]
fn unsaved_text_wins_until_the_file_is_closed() {
    let mut project = open(&[("brink.toml", CONFIG), ("main.ink", MAIN)]);
    project.apply([edit("main.ink", "-> nowhere\n")]);
    assert_eq!(unsaved(&project), ["main.ink"]);
    assert!(!plays(&project));

    project.apply([close("main.ink")]);
    assert_eq!(unsaved(&project), NONE);
    assert_eq!(project.text("main.ink"), Some(MAIN));
    assert!(plays(&project));
}

#[test]
fn undoing_every_edit_leaves_nothing_to_save() {
    let mut project = open(&[("brink.toml", CONFIG), ("main.ink", MAIN)]);
    project.apply([edit("main.ink", "Bye.\n")]);
    project.apply([edit("main.ink", MAIN)]);
    assert_eq!(unsaved(&project), NONE);
}

#[test]
fn a_change_on_disk_does_not_replace_unsaved_text() {
    let mut project = open(&[("brink.toml", CONFIG), ("main.ink", MAIN)]);
    project.apply([edit("main.ink", "Mine.\n")]);
    assert_eq!(conflicts(&project), NONE);

    project.apply([write("main.ink", "Theirs.\n")]);
    assert_eq!(project.text("main.ink"), Some("Mine.\n"));
    assert_eq!(conflicts(&project), ["main.ink"]);

    // Still there after more typing, and gone once the author saves.
    project.apply([edit("main.ink", "Mine, longer.\n")]);
    assert_eq!(conflicts(&project), ["main.ink"]);
    project.apply([save("main.ink", "Mine, longer.\n")]);
    assert_eq!(conflicts(&project), NONE);
    assert_eq!(unsaved(&project), NONE);
}

#[test]
fn a_conflict_ends_when_the_disk_goes_back_or_catches_up() {
    let mut project = open(&[("brink.toml", CONFIG), ("main.ink", MAIN)]);
    project.apply([edit("main.ink", "Mine.\n"), write("main.ink", "Theirs.\n")]);
    project.apply([write("main.ink", MAIN)]);
    assert_eq!(conflicts(&project), NONE);
    assert_eq!(unsaved(&project), ["main.ink"]);

    project.apply([write("main.ink", "Mine.\n")]);
    assert_eq!(conflicts(&project), NONE);
    assert_eq!(unsaved(&project), NONE);
}

#[test]
fn a_deleted_file_with_unsaved_text_is_a_conflict_and_stays() {
    let mut project = open(&[("brink.toml", CONFIG), ("main.ink", MAIN)]);
    project.apply([edit("main.ink", "Mine.\n"), delete("main.ink")]);
    assert_eq!(conflicts(&project), ["main.ink"]);
    assert_eq!(project.text("main.ink"), Some("Mine.\n"));

    project.apply([close("main.ink")]);
    assert_eq!(project.text("main.ink"), None);
}

#[test]
fn typing_while_a_save_runs_keeps_the_later_text() {
    let mut project = open(&[("brink.toml", CONFIG), ("main.ink", MAIN)]);
    project.apply([edit("main.ink", "One.\n"), edit("main.ink", "One. Two.\n")]);
    project.apply([save("main.ink", "One.\n")]);
    assert_eq!(project.text("main.ink"), Some("One. Two.\n"));
    assert_eq!(unsaved(&project), ["main.ink"]);
    assert_eq!(conflicts(&project), NONE);
}

#[test]
fn a_new_file_that_is_not_saved_yet_can_be_included() {
    let main = "INCLUDE hall.ink\n-> hall\n";
    let mut project = open(&[("brink.toml", CONFIG), ("main.ink", main)]);
    assert!(!plays(&project));
    project.apply([edit("hall.ink", "=== hall ===\nDust.\n-> END\n")]);
    assert!(plays(&project));
    assert!(!plays(&project.saved_copy()));
}

#[test]
fn an_export_has_only_what_is_saved() {
    let mut project = open(&[("brink.toml", CONFIG), ("main.ink", MAIN)]);
    project.apply([
        edit("main.ink", "-> nowhere\n"),
        Change::Overrides(OptionOverrides {
            debug_info: true,
            ..OptionOverrides::default()
        }),
    ]);
    let saved = project.saved_copy();
    assert_eq!(saved.text("main.ink"), Some(MAIN));
    assert!(saved.settings().options.emit_debug_info);
    assert!(plays(&saved));
    assert!(!plays(&project));
}

#[test]
fn a_file_opened_with_unsaved_text_still_needs_the_saved_one() {
    let mut project = LiveProject::new();
    project.apply([
        write("brink.toml", CONFIG),
        edit("main.ink", "-> nowhere\n"),
    ]);
    assert_eq!(needed(&project), ["main.ink"]);
    project.apply([write("main.ink", MAIN)]);
    assert_eq!(project.text("main.ink"), Some("-> nowhere\n"));
    assert_eq!(conflicts(&project), NONE);
    assert!(plays(&project.saved_copy()));
}

// ── The story as one value ───────────────────────────────────────────

#[test]
fn an_environment_compiles_to_the_same_story() {
    let config = "[project]\nentry = \"main.ink\"\n\n[host]\nmanifest = \"host.json\"\n";
    let mut project = open(&[
        ("brink.toml", config),
        ("host.json", "{}"),
        ("main.ink", "INCLUDE hall.ink\n-> hall\n"),
        ("hall.ink", "=== hall ===\nDust.\n-> END\n"),
    ]);
    project.apply([edit("hall.ink", "=== hall ===\nNo dust.\n-> END\n")]);
    let environment = project.environment();
    let keys: Vec<&str> = environment.source_keys().collect();
    assert_eq!(keys, ["brink.toml", "hall.ink", "host.json", "main.ink"]);

    let stored = serde_json::to_string(&environment).unwrap();
    let environment: Environment = serde_json::from_str(&stored).unwrap();
    let again = LiveProject::from_environment(&environment);
    assert_eq!(again.compile().unwrap(), project.compile().unwrap());
    assert_eq!(again.environment(), environment);
}

#[test]
fn anything_a_story_is_compiled_from_changes_its_environment() {
    let mut project = open(&[("brink.toml", CONFIG), ("main.ink", MAIN)]);
    let mut hashes = vec![project.environment().content_hash()];
    let strict = OptionOverrides {
        deny_warnings: Some(true),
        ..OptionOverrides::default()
    };
    for change in [
        edit("main.ink", "Bye.\n-> END\n"),
        edit(
            "brink.toml",
            &format!("{CONFIG}\n[lints]\nE014 = \"deny\"\n"),
        ),
        Change::Overrides(strict),
    ] {
        project.apply([change]);
        hashes.push(project.environment().content_hash());
    }
    let different: BTreeSet<_> = hashes.iter().collect();
    assert_eq!(different.len(), hashes.len());
}

// ── `INCLUDE` ────────────────────────────────────────────────────────

#[test]
fn an_include_of_a_missing_file_is_an_error_on_its_line() {
    let main = "INCLUDE hall.ink\nHello.\n-> END\n";
    let mut project = open(&[("brink.toml", CONFIG), ("main.ink", main)]);
    let found = errors(&project, "main.ink");
    assert_eq!(found.len(), 1, "{found:?}");
    let (code, at, message) = &found[0];
    assert_eq!((*code, at.as_str()), (DiagnosticCode::E202, "hall.ink"));
    assert!(message.contains("there is no file `hall.ink`"), "{message}");

    let product = project.compile().unwrap();
    assert!(product.story.is_none());
    assert_eq!(product.errors.len(), 1, "{:?}", product.errors);

    project.apply([write("hall.ink", "VAR dust = 1\n")]);
    assert_eq!(errors(&project, "main.ink"), []);
    assert!(plays(&project));

    project.apply([delete("hall.ink")]);
    assert_eq!(errors(&project, "main.ink").len(), 1);
}

#[test]
fn a_missing_file_that_the_story_does_not_reach_does_not_stop_it() {
    let mut project = open(&[("brink.toml", CONFIG), ("main.ink", MAIN)]);
    project.apply([write("draft.ink", "INCLUDE gone.ink\n")]);
    load(&mut project, &[]);
    assert_eq!(errors(&project, "draft.ink").len(), 1);
    assert!(plays(&project));
}

#[test]
fn an_include_path_from_the_wrong_folder_says_what_to_write() {
    let project = open(&[
        ("brink.toml", CONFIG),
        (
            "main.ink",
            "INCLUDE rooms/hall.ink\nINCLUDE rooms/attic.ink\n",
        ),
        ("rooms/hall.ink", "INCLUDE attic.ink\n"),
        ("rooms/attic.ink", "VAR bats = 3\n"),
    ]);
    let found = errors(&project, "rooms/hall.ink");
    assert_eq!(found.len(), 1, "{found:?}");
    let message = &found[0].2;
    assert!(
        message.contains("write `INCLUDE rooms/attic.ink`"),
        "{message}"
    );
}

#[test]
fn a_file_outside_the_folder_is_used_only_if_the_program_allows_it() {
    let main = "INCLUDE ../shared/inn.ink\n-> inn\n";
    let mut project = open(&[("brink.toml", CONFIG), ("main.ink", main)]);
    let found = errors(&project, "main.ink");
    let outside = (found.iter()).any(|(code, _, message)| {
        *code == DiagnosticCode::E202
            && message.contains("outside the project's folder. Add `--allow-include ../shared`")
    });
    assert!(outside, "{found:?}");

    project.apply([write("../shared/inn.ink", "=== inn ===\nBeds.\n-> END\n")]);
    assert!(plays(&project));

    // Once nothing includes it, it isn't part of the project.
    project.apply([edit("main.ink", "-> inn\n-> END\n")]);
    assert_eq!(project.text("../shared/inn.ink"), None);
    assert!(!plays(&project));
    project.apply([edit("main.ink", main)]);
    assert_eq!(needed(&project), ["../shared/inn.ink"]);
}

#[test]
fn includes_that_go_around_are_an_error_on_each_of_them() {
    let mut project = open(&[
        ("brink.toml", CONFIG),
        ("main.ink", "INCLUDE a.ink\nHello.\n-> END\n"),
        ("a.ink", "INCLUDE b.ink\n"),
        ("b.ink", "INCLUDE a.ink\n"),
    ]);
    assert_eq!(errors(&project, "main.ink"), []);
    for (path, at) in [("a.ink", "b.ink"), ("b.ink", "a.ink")] {
        let found = errors(&project, path);
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(
            (found[0].0, found[0].1.as_str()),
            (DiagnosticCode::E203, at)
        );
    }
    assert!(!plays(&project));

    project.apply([edit("b.ink", "VAR dust = 1\n")]);
    assert!(plays(&project));
}

#[test]
fn a_file_that_includes_itself_is_an_error() {
    let project = open(&[("brink.toml", CONFIG), ("main.ink", "INCLUDE main.ink\n")]);
    assert_eq!(errors(&project, "main.ink")[0].0, DiagnosticCode::E203);
    assert!(!plays(&project));
}

// ── `brink.toml` ─────────────────────────────────────────────────────

#[test]
fn editing_brink_toml_takes_effect_before_it_is_saved() {
    let mut project = open(&[("brink.toml", CONFIG), ("main.ink", MAIN)]);
    project.apply([edit(
        "brink.toml",
        &format!("{CONFIG}dialect = \"brink\"\n"),
    )]);
    assert_eq!(project.settings().options.dialect, Dialect::Brink);
    project.apply([close("brink.toml")]);
    assert_eq!(project.settings().options.dialect, Dialect::StrictInk);
}

#[test]
fn a_broken_brink_toml_keeps_the_last_settings_but_compiles_nothing() {
    let config = format!("{CONFIG}dialect = \"brink\"\n");
    let mut project = open(&[("brink.toml", &config), ("main.ink", "-> nowhere\n")]);
    let before = errors(&project, "main.ink");
    assert_ne!(before, []);

    project.apply([edit("brink.toml", "[project\n")]);
    assert_eq!(project.settings().options.dialect, Dialect::Brink);
    assert_eq!(errors(&project, "main.ink"), before);
    assert!(matches!(project.compile(), Err(Blocked::Settings(_))));

    // Other files can still be edited meanwhile.
    project.apply([edit("main.ink", MAIN)]);
    assert_eq!(errors(&project, "main.ink"), []);

    project.apply([edit("brink.toml", CONFIG)]);
    assert_eq!(project.settings().options.dialect, Dialect::StrictInk);
    assert!(plays(&project));
}

#[test]
fn a_project_opened_with_a_broken_brink_toml_shows_only_that() {
    let mut project = open(&[("brink.toml", "[project\n")]);
    project.apply([write("main.ink", "-> nowhere\n")]);
    assert!(project.settings().error.is_some());
    assert_eq!(errors(&project, "main.ink"), []);

    project.apply([edit("brink.toml", CONFIG)]);
    assert_ne!(errors(&project, "main.ink"), []);
}

#[test]
fn only_story_files_can_be_included_from_outside_the_folder() {
    // `brink.toml` may name a file outside, but that doesn't make it a story.
    let config = "[project]\nentry = \"main.ink\"\n\n[host]\nmanifest = \"../host.json\"\n";
    let main = "INCLUDE ../host.json\nHello.\n-> END\n";
    let mut project = LiveProject::new();
    project.apply([
        write("brink.toml", config),
        write("main.ink", main),
        write("../host.json", "{}"),
    ]);
    assert_eq!(needed(&project), NONE);
    assert!(project.settings().error.is_none());
    let found = errors(&project, "main.ink");
    assert_eq!(found[0].0, DiagnosticCode::E202, "{found:?}");
    assert!(found[0].2.contains("only `.ink` files"), "{found:?}");
    assert!(!plays(&project));
}

#[test]
fn a_file_that_cannot_be_read_says_why() {
    let unreadable = |path: &str| Change::OnDisk {
        path: path.to_owned(),
        found: Found::Unreadable("it isn't text".to_owned()),
    };
    let main = "INCLUDE hall.ink\n-> END\n";
    let mut project = open(&[("brink.toml", CONFIG), ("main.ink", main)]);
    project.apply([unreadable("hall.ink")]);
    let found = errors(&project, "main.ink");
    assert!(found[0].2.contains("can't read `hall.ink`: it isn't text"));

    project.apply([unreadable("main.ink")]);
    let error = project.compile().expect_err("no main file").to_string();
    assert_eq!(error, "can't read `main.ink`: it isn't text");

    project.apply([
        write("main.ink", MAIN),
        unreadable("brink.toml"),
        Change::ConfigShownAs("/game/brink.toml".to_owned()),
    ]);
    let error = project.compile().expect_err("no settings").to_string();
    assert_eq!(error, "failed to read /game/brink.toml: it isn't text");
}

#[test]
fn a_main_file_that_is_not_there_is_named() {
    let project = open(&[("brink.toml", CONFIG)]);
    let error = project.compile().expect_err("no main file").to_string();
    assert_eq!(error, "there is no file `main.ink`");
}

#[test]
fn an_include_written_for_the_old_rule_asks_for_the_file_it_meant() {
    let project = open(&[
        ("brink.toml", CONFIG),
        ("main.ink", "INCLUDE rooms/hall.ink\n"),
        ("rooms/hall.ink", "INCLUDE attic.ink\n"),
        ("rooms/attic.ink", "Dust.\n"),
    ]);
    let found = errors(&project, "rooms/hall.ink");
    assert!(found[0].2.contains("INCLUDE rooms/attic.ink"), "{found:?}");
}

#[test]
fn errors_come_with_the_projects_severity_and_without_what_is_turned_off() {
    let main = "-> END\nNever.\n";
    let severities = |lints: &str, main: &str| {
        let config = format!("{CONFIG}\n[lints]\n{lints}\n");
        let project = open(&[("brink.toml", &config), ("main.ink", main)]);
        let found = project.all_diagnostics().into_iter();
        found.map(|problem| problem.severity).collect::<Vec<_>>()
    };
    assert_eq!(severities("", main), [Severity::Warning]);
    assert_eq!(severities("E033 = \"deny\"", main), [Severity::Error]);
    assert_eq!(severities("E033 = \"allow\"", main), []);
    let suppressed = format!("// brink-disable-file E033\n{main}");
    assert_eq!(severities("", &suppressed), []);
}

// ── `.brink` files ───────────────────────────────────────────────────

#[test]
fn a_brink_file_that_cannot_be_read_stops_the_story_it_is_part_of() {
    let unreadable = || Change::OnDisk {
        path: "shop.brink".to_owned(),
        found: Found::Unreadable("it isn't text".to_owned()),
    };
    let main = ("main.brink", "flow main() { Hello. }");
    let mut project = open(&[("brink.toml", "[project]\nentry = \"main.brink\"\n"), main]);
    project.apply([unreadable()]);
    let error = project.compile().expect_err("part of it").to_string();
    assert_eq!(error, "can't read `shop.brink`: it isn't text");

    let mut project = open(&[("brink.toml", CONFIG), ("main.ink", MAIN)]);
    project.apply([unreadable()]);
    assert!(plays(&project));
}

#[test]
fn a_brink_file_outside_the_folder_is_never_part_of_the_story() {
    let mut project = open(&[
        ("brink.toml", "[project]\nentry = \"main.brink\"\n"),
        ("main.brink", "flow main() { Hello. }"),
    ]);
    project.apply([write("../escape.brink", "flow escape() { Bye. }")]);
    assert!(project.db().file_id("../escape.brink").is_none());
}

const SHOP: &str = "pub flow shop() {\n  Closed.\n  -> END\n}\n";

#[test]
fn a_brink_file_without_a_brink_toml_stands_alone() {
    let script = "use story::shop::{shop};\nflow main() {\n  -> shop\n}\n";
    let mut project = open(&[]);
    project.apply([
        write("main.brink", script),
        write("shop.brink", SHOP),
        Change::MainFile(Some("main.brink".to_owned())),
    ]);
    let found = errors(&project, "main.brink");
    let import = found
        .iter()
        .find(|(code, ..)| *code == DiagnosticCode::E204);
    let (_, at, message) = import.expect("says why");
    assert_eq!(at, "story::shop");
    assert!(message.contains("brink.toml"), "{message}");
    assert!(!plays(&project));

    project.apply([write("brink.toml", "")]);
    assert_eq!(errors(&project, "main.brink"), []);
    assert!(plays(&project));
}

#[test]
fn a_brink_file_without_a_brink_toml_is_checked_but_not_compiled_with_another() {
    let mut project = open(&[]);
    project.apply([
        write("main.brink", "flow main() {\n  Hello.\n}\n"),
        write("draft.brink", "flow draft() {\n  -> nowhere\n}\n"),
        Change::MainFile(Some("main.brink".to_owned())),
    ]);
    assert!(!errors(&project, "draft.brink").is_empty());
    assert!(plays(&project));

    project.apply([write("brink.toml", "")]);
    assert!(!plays(&project), "now the draft is part of the story");
}

// ── A folder inside the one that paths start at ──────────────────────

const IN_GAME: &[(&str, &str)] = &[
    (
        "brink.toml",
        "[project]\nentry = \"main.ink\"\n\n[host]\nmanifest = \"host.json\"\n",
    ),
    ("main.ink", "INCLUDE parts/shop.ink\n-> shop\n"),
    ("parts/shop.ink", "=== shop ===\n{~Open.|Closed.}\n-> END\n"),
    ("host.json", "{}"),
];

#[test]
fn a_project_in_a_sub_folder_compiles_to_the_same_story() {
    let at_the_top = open(IN_GAME);
    let mut in_game = open(&[]);
    let files = IN_GAME.iter();
    in_game.apply(files.map(|(path, text)| write(&format!("game/{path}"), text)));
    in_game.apply([Change::Folder("game".to_owned())]);
    in_game.load(|_| Found::Missing);

    assert_eq!(in_game.main_file().as_deref(), Some("game/main.ink"));
    assert!(in_game.settings().error.is_none());
    let story = |project: &LiveProject| project.compile().unwrap().story.unwrap();
    assert_eq!(
        format!("{:?}", story(&in_game)),
        format!("{:?}", story(&at_the_top))
    );
    assert_eq!(in_game.environment(), at_the_top.environment());
}

#[test]
fn files_next_to_the_projects_folder_are_outside_it() {
    let mut project = LiveProject::new();
    project.apply([
        Change::Folder("game".to_owned()),
        write("game/brink.toml", "[project]\nentry = \"main.ink\"\n"),
        write("game/main.ink", "INCLUDE ../shared/shop.ink\n-> shop\n"),
        write("shared/shop.ink", "=== shop ===\nOpen.\n-> END\n"),
        write("shared/other.ink", "=== shop ===\nClosed.\n-> END\n"),
    ]);
    assert!(plays(&project), "an included one is used");
    assert!(project.db().file_id("shared/other.ink").is_none());
}

#[test]
fn modules_are_named_from_the_projects_folder() {
    let mut project = LiveProject::new();
    project.apply([
        Change::Folder("game".to_owned()),
        write("game/brink.toml", "[project]\nentry = \"main.brink\"\n"),
        write(
            "game/main.brink",
            "use story::shop::{shop};\nflow main() {\n  -> shop\n}\n",
        ),
        write("game/shop.brink", SHOP),
    ]);
    project.load(|_| Found::Missing);
    assert_eq!(errors(&project, "game/main.brink"), []);
    assert!(plays(&project));
}

#[test]
fn a_program_can_choose_the_dialogue_conventions() {
    let config = "[dialogue]\npreset = \"at-cue\"\n";
    let mut project = open(&[("brink.toml", config), ("main.ink", "Hello.\n")]);
    let name = |project: &LiveProject| {
        let dialogue = project.db().dialect_config();
        dialogue.map(|dialogue| dialogue.name.clone())
    };
    assert_eq!(name(&project).as_deref(), Some("at-cue"));
    let own = brink_ir::DialogueDialect {
        name: "own".to_owned(),
        ..brink_ir::DialogueDialect::default()
    };
    project.apply([Change::Dialogue(Some(own))]);
    assert_eq!(name(&project).as_deref(), Some("own"));
    project.apply([Change::Dialogue(None)]);
    assert_eq!(name(&project).as_deref(), Some("at-cue"));
}

// ── Last good versions ───────────────────────────────────────────────

/// The names of a project, sorted.
fn names(project: &LiveProject) -> Vec<String> {
    let names = project.names();
    let own = names.index.symbols.values();
    let own = own.filter(|symbol| !project.db().is_library_file(symbol.file));
    let mut own: Vec<String> = own.map(|symbol| symbol.name.clone()).collect();
    own.sort();
    own
}

#[test]
fn a_syntax_error_hides_no_names_from_completion() {
    let good = "VAR gold = 1\n-> shop\n=== shop\n-> road\n=== road\n-> END\n";
    let broken = good.replace("=== shop", "=== ");
    let mut project = open(&[("brink.toml", CONFIG), ("main.ink", good)]);
    assert_eq!(names(&project), ["gold", "road", "shop"]);

    project.apply([edit("main.ink", &broken)]);
    project.apply([edit("main.ink", &format!("{broken}Hi."))]);
    assert_eq!(names(&project), ["gold", "road", "shop"]);
    // The errors are about the text there is.
    let found = errors(&project, "main.ink");
    assert!(
        found.iter().any(|(code, ..)| *code == DiagnosticCode::E024),
        "{found:?}"
    );

    // Without an error, a name that is gone was taken out on purpose.
    project.apply([edit("main.ink", &good.replace("shop", "store"))]);
    assert_eq!(names(&project), ["gold", "road", "store"]);
}

// ── Questions while the author types ─────────────────────────────────

#[test]
fn an_edit_ends_a_question_about_the_story_before_it() {
    let mut project = open(&[("brink.toml", CONFIG), ("main.ink", MAIN)]);
    let snapshot = project.snapshot();
    let (started, has_started) = std::sync::mpsc::channel();
    let question = std::thread::spawn(move || {
        snapshot.ask(|project| {
            started.send(()).expect("the test waits for it");
            loop {
                project.db().names();
            }
        })
    });
    has_started.recv().expect("the question starts");
    project.apply([edit("main.ink", "-> nowhere\n")]);
    let answer: Option<()> = question.join().expect("it stops without a failure");
    assert_eq!(answer, None);
    assert_eq!(errors(&project, "main.ink").len(), 1);
}

#[test]
fn a_question_gets_its_answer_if_nothing_changes() {
    let project = open(&[("brink.toml", CONFIG), ("main.ink", "-> nowhere\n")]);
    let answer = project
        .snapshot()
        .ask(|project| errors(project, "main.ink"));
    assert_eq!(answer, Some(errors(&project, "main.ink")));
}
