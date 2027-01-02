//! Opening a project from its files and compiling it. What the project does
//! with them is tested with `LiveProject`, in `brink-db`.

#![expect(clippy::expect_used, reason = "fixture helpers of tests")]

use std::collections::BTreeMap;

use brink_compiler::project::{ProjectFolder, compile, open};
use brink_compiler::{AnalysisOptions, CompileError, CompileOutput, DiagnosticCode, Severity};
use brink_db::{Change, Found, LiveProject};
use brink_db::{Dialect, LintLevel};
use brink_environment::{ManifestSource, OptionOverrides};
use brink_source_tree::InMemory;

/// A logic line that does nothing, which is a warning.
const WARNS: &str = "Hello.\n~\n-> END\n";

const MANIFEST: &str = r#"{ "types": [ { "name": "Mood", "base": "string" } ] }"#;

fn project_with(files: &[(&str, &str)], main: &str, overrides: &OptionOverrides) -> LiveProject {
    let files = files
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()));
    let tree = InMemory::new(files.collect::<BTreeMap<_, _>>());
    open(&tree, main, overrides).expect("opens")
}

fn project(files: &[(&str, &str)], main: &str) -> LiveProject {
    project_with(files, main, &OptionOverrides::default())
}

fn files_of(project: &LiveProject) -> Vec<&str> {
    let db = project.db();
    let mut paths: Vec<&str> = db.file_ids().filter_map(|id| db.file_path(id)).collect();
    paths.sort_unstable();
    paths
}

fn blocked(project: &LiveProject) -> String {
    let error = compile(project).expect_err("nothing to compile");
    assert!(matches!(error, CompileError::Blocked(_)), "{error:?}");
    error.to_string()
}

fn codes(result: Result<CompileOutput, CompileError>) -> Vec<(DiagnosticCode, Severity)> {
    let found = match result {
        Ok(output) => output.warnings,
        Err(CompileError::Diagnostics(found)) => found,
        Err(error) => unreachable!("{error:?}"),
    };
    found.iter().map(|d| (d.code, d.severity)).collect()
}

// ── Which files ──────────────────────────────────────────────────────

#[test]
fn an_ink_story_is_what_its_main_file_includes() {
    let project = project(
        &[
            ("main.ink", "INCLUDE lib.ink\nHello.\n-> END\n"),
            ("lib.ink", "== helper ==\n-> DONE\n"),
            ("unreferenced.ink", "== orphan ==\n-> DONE\n"),
            ("shop.brink", "flow shop() {}"),
        ],
        "main.ink",
    );
    assert_eq!(files_of(&project), ["lib.ink", "main.ink"]);
    assert!(compile(&project).is_ok());
}

#[test]
fn a_brink_story_is_every_brink_file_in_the_folder() {
    let files = [
        ("brink.toml", "[project]\n"),
        ("main.brink", "flow main() {}"),
        ("lib/util.brink", "flow util() {}"),
        ("README.md", "not a story"),
        ("other/brink.toml", "[project]\n"),
        ("other/main.brink", "flow main() {}"),
    ];
    let preset = "std/conventions/screenplay.brink";
    let main = "main.brink";
    assert_eq!(
        files_of(&project(&files, main)),
        ["lib/util.brink", main, preset]
    );
    // Without a `brink.toml` it stands alone.
    assert_eq!(files_of(&project(&files[1..3], main)), [main, preset]);
}

#[test]
fn a_missing_main_file_is_named() {
    let message = blocked(&project(&[], "main.ink"));
    assert_eq!(message, "there is no file `main.ink`");
}

// ── `brink.toml` ─────────────────────────────────────────────────────

#[test]
fn the_settings_are_those_of_the_folders_brink_toml() {
    let config = ("brink.toml", "[project]\ndialect = \"brink\"\n");
    let main = "chapters/main.ink";
    let with = project(&[config, (main, "Hello.\n")], main);
    assert_eq!(with.settings().options.dialect, Dialect::Brink);
    let without = project(&[(main, "Hello.\n")], main);
    assert_eq!(without.settings().options, AnalysisOptions::default());
}

#[test]
fn a_broken_brink_toml_stops_the_compile_and_is_named() {
    let config = ("brink.toml", "[project]\ndialect = \"sideways\"\n");
    let project = project(&[config, ("main.brink", "flow main() {}")], "main.brink");
    assert!(blocked(&project).contains("brink.toml"));
}

#[test]
fn an_unreadable_brink_toml_stops_the_compile_and_is_named() {
    let dir = std::env::temp_dir().join(format!("brink-unreadable-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    // Not UTF-8.
    std::fs::write(dir.join("brink.toml"), [0x80_u8, 0x81, 0x82]).unwrap();
    std::fs::write(dir.join("main.brink"), "flow main() {}").unwrap();
    let (tree, _) = ProjectFolder::of(&dir.join("main.brink"));
    let project = open(&tree, "main.brink", &OptionOverrides::default()).expect("opens");
    assert!(blocked(&project).contains("brink.toml"));
    std::fs::remove_dir_all(&dir).unwrap();
}

// ── The host manifest (#1784) ────────────────────────────────────────

fn with_manifest(manifest: Option<&str>, source: ManifestSource) -> LiveProject {
    let config = "[project]\nentry = \"main.ink\"\n[host]\nmanifest = \"build/host.json\"\n";
    let mut files = vec![("brink.toml", config), ("main.ink", "Hello.\n")];
    files.extend(manifest.map(|text| ("build/host.json", text)));
    let overrides = OptionOverrides {
        host_manifest: source,
        ..OptionOverrides::default()
    };
    project_with(&files, "main.ink", &overrides)
}

fn manifest_type(project: &LiveProject) -> Option<&str> {
    let manifest = project.settings().options.host_manifest.as_ref()?;
    Some(manifest.types[0].name.as_str())
}

#[test]
fn the_manifest_that_brink_toml_names_is_used() {
    let project = with_manifest(Some(MANIFEST), ManifestSource::FromConfig);
    assert_eq!(manifest_type(&project), Some("Mood"));
}

#[test]
fn a_manifest_that_is_missing_or_broken_stops_the_compile_and_is_named() {
    for manifest in [None, Some("{\n  \"types\": 3\n}")] {
        let message = blocked(&with_manifest(manifest, ManifestSource::FromConfig));
        assert!(message.contains("build/host.json"), "{message}");
    }
}

#[test]
fn the_named_manifest_is_not_read_if_the_program_has_its_own_or_wants_none() {
    let own = MANIFEST.replace("Mood", "Given");
    let own = ManifestSource::Registered(serde_json::from_str(&own).unwrap());
    assert_eq!(manifest_type(&with_manifest(None, own)), Some("Given"));
    let none = with_manifest(None, ManifestSource::NotLoaded);
    assert_eq!(manifest_type(&none), None);
    assert!(compile(&none).is_ok());
}

// ── Severities ───────────────────────────────────────────────────────

#[test]
fn brink_toml_and_flags_decide_what_stops_a_compile() {
    let level = |level| OptionOverrides {
        lints: BTreeMap::from([("E014".to_owned(), level)]),
        ..OptionOverrides::default()
    };
    let deny_all = OptionOverrides {
        deny_warnings: Some(true),
        ..OptionOverrides::default()
    };
    let unset = OptionOverrides::default();
    let (denied, all) = ("E014 = \"deny\"", "deny-warnings = true");
    let (warning, error) = (Some(Severity::Warning), Some(Severity::Error));
    for (lints, flags, expected) in [
        ("", &unset, warning),
        (denied, &unset, error),
        (all, &unset, error),
        ("", &level(LintLevel::Deny), error),
        ("", &deny_all, error),
        // The flag wins.
        (denied, &level(LintLevel::Allow), None),
    ] {
        let config = format!("[lints]\n{lints}\n");
        let files = [("brink.toml", config.as_str()), ("main.ink", WARNS)];
        let result = compile(&project_with(&files, "main.ink", flags));
        assert_eq!(result.is_err(), expected == error, "{lints} {flags:?}");
        let expected: Vec<_> = expected
            .map(|s| (DiagnosticCode::E014, s))
            .into_iter()
            .collect();
        assert_eq!(codes(result), expected, "{lints} {flags:?}");
    }
}

#[test]
fn an_error_stops_the_compile() {
    // Extensions aren't allowed in strict ink.
    let source = "VAR arr = 0\n~ { arr = #[1, 2, 3] }\n-> END\n";
    let result = compile(&project(&[("main.ink", source)], "main.ink"));
    assert!(matches!(result, Err(CompileError::Diagnostics(_))));
}

// ── The standard library (#2080) ─────────────────────────────────────

/// Its names used to collide with the project's own (#3865), here a struct
/// and an external function that the library has too.
#[test]
fn an_ink_story_does_not_get_the_library() {
    let source =
        "EXTERNAL scene_entered(title, slug)\nSTRUCT Cue = #{\n  who: string,\n}\nHello.\n-> END\n";
    let config = ("brink.toml", "[project]\ndialect = \"brink\"\n");
    let output = compile(&project(&[config, ("story.ink", source)], "story.ink")).unwrap();
    assert!(output.warnings.is_empty(), "{:?}", output.warnings);
    assert_eq!(output.data.externals.len(), 1);
}

#[test]
fn a_brink_story_is_compiled_with_the_library() {
    let output = compile(&project(
        &[("main.brink", "flow main() { Hello. }")],
        "main.brink",
    ))
    .unwrap();
    assert!(output.warnings.is_empty(), "{:?}", output.warnings);
    // The screenplay preset declares it.
    let names = output.data.externals.iter();
    let mut names = names.map(|e| output.data.name_table[e.name.0 as usize].as_str());
    assert!(names.any(|name| name == "scene_entered"));
}

#[test]
fn a_projects_own_file_replaces_the_librarys() {
    let (path, own) = (
        "std/conventions/screenplay.brink",
        "flow overridden() { Mine. }",
    );
    let files = [
        ("brink.toml", ""),
        ("main.brink", "flow main() {}"),
        (path, own),
    ];
    let project = project(&files, "main.brink");
    let id = project.db().file_id(path).expect("in the project");
    assert_eq!(project.db().source(id), Some(own));
}

/// An editor's project can have `.brink` files beside an `.ink` story, and then
/// the library's names are in its index. One of the story's own that is dropped
/// for one of those must not go quietly (#2240, #2262).
#[test]
fn a_name_dropped_for_one_of_the_librarys_is_reported() {
    for (declaration, code) in [
        (
            "STRUCT Cue = #{\n  speaker: string,\n}",
            DiagnosticCode::E181,
        ),
        ("EXTERNAL scene_entered(title, slug)", DiagnosticCode::E184),
    ] {
        let source = format!("{declaration}\nHello.\n-> END\n");
        let config = ("brink.toml", "[project]\ndialect = \"brink\"\n");
        let mut project = project(&[config, ("story.ink", &source)], "story.ink");
        project.apply([Change::OnDisk {
            path: "other.brink".to_owned(),
            found: Found::Text("flow other() {}".to_owned()),
        }]);
        let found = codes(compile(&project));
        assert!(found.iter().any(|(found, _)| *found == code), "{found:?}");
    }
}
