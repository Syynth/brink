//! Two `.brink` files may each have a struct and a function of the same name.
//! In each file the name means that file's own, or what its `use` lines say
//! (issues #2990, #3914).
//!
//! Every project here is checked twice, with the second file sorted before and
//! after `main.brink`: which of the two was picked used to depend on that.

use brink_db::ProjectDb;
use brink_ir::Severity;

/// What `inn.brink` has, next to what each test adds to `main.brink`.
const INN: &str = r#"pub struct Guest {
  hp: string,
  bed: int
}
pub fn boost(g: Guest): string { return g.hp + "!"; }
pub var h = Guest { hp: "x", bed: 2 }
pub fn make(): Guest { return Guest { hp: "m", bed: 5 }; }
pub fn show(): string { let s = h.boost(); return s + "?"; }
"#;

/// A `Guest` and a `boost` that are `main.brink`'s own.
const OWN: &str = r"struct Guest {
  hp: int
}
fn boost(g: Guest): int { return g.hp + 1; }
fn hurt(ref g: Guest) { g.hp = g.hp - 1; }
fn hit(g: Guest): int { return g.hp; }
var g = Guest { hp: 3 }
";

struct Played {
    /// The errors, each as its code and message. The Problems panel, the whole
    /// project and the compiler all agree on them.
    errors: Vec<String>,
    text: String,
}

/// Compile and play `main.brink` next to a second file called `other`.
/// `OTHER` in either source stands for that name.
fn play(main: &str, other: &str, other_source: &str) -> Played {
    let mut db = ProjectDb::new();
    let named = |source: &str| source.replace("OTHER", other);
    let mut sources = [
        ("main.brink".to_owned(), named(main)),
        (format!("{other}.brink"), named(other_source)),
    ];
    // As the compiler adds them.
    sources.sort();
    let files = sources.map(|(path, source)| db.set_file(&path, source));
    db.set_entry("main.brink");

    let errors = |diagnostics: &[brink_ir::Diagnostic]| {
        let mut errors: Vec<_> = diagnostics
            .iter()
            .filter(|d| d.code.severity() == Severity::Error)
            .map(|d| format!("{} {}", d.code.as_str(), d.message))
            .collect();
        errors.sort();
        errors
    };
    let panel: Vec<_> = files
        .iter()
        .filter_map(|&file| db.diagnostics(file))
        .flatten()
        .cloned()
        .collect();
    let panel = errors(&panel);
    assert_eq!(panel, errors(&db.analysis().diagnostics), "{main}");
    assert_eq!(
        panel,
        errors(&db.analysis_for_members(&files).diagnostics),
        "{main}"
    );
    let product = db.story_data();
    let compiled = product.map(|p| errors(&p.errors)).unwrap_or_default();
    assert_eq!(panel, compiled, "{main}");

    let story = product.and_then(|p| p.story.as_ref());
    Played {
        text: story.map(|data| run(data)).unwrap_or_default(),
        errors: panel,
    }
}

fn run(data: &brink_format::StoryData) -> String {
    let linked = brink_runtime::link(data);
    assert!(linked.is_ok(), "{:?}", linked.err());
    let Ok((program, lines)) = linked else {
        return String::new();
    };
    let mut story = brink_runtime::Story::<brink_runtime::DotNetRng>::new(program.into(), lines);
    let steps = story.continue_maximally();
    assert!(steps.is_ok(), "{:?}", steps.err());
    steps
        .unwrap_or_default()
        .into_iter()
        .filter_map(|step| match step {
            brink_runtime::Step::Line(line) => Some(line.text),
            _ => None,
        })
        .collect()
}

/// `main.brink`: a `use` line for `names`, its own `Guest`, and `flow main`.
fn with_own(names: &str, body: &str) -> String {
    format!("use story::OTHER::{{{names}}};\n{OWN}flow main() {{\n{body}\n  -> END\n}}\n")
}

/// Plays `main`, and it prints `text`, wherever the second file sorts.
fn plays(main: &str, text: &str) {
    for other in ["inn", "zoo"] {
        let played = play(main, other, INN);
        assert_eq!(played.errors, Vec::<String>::new(), "{other}: {main}");
        assert_eq!(played.text.trim_end(), text, "{other}: {main}");
    }
}

/// `main` has exactly these errors.
fn fails(main: &str, expected: &[&str]) {
    for other in ["inn", "zoo"] {
        let played = play(main, other, INN);
        let expected: Vec<_> = expected.iter().map(|e| e.replace("OTHER", other)).collect();
        assert_eq!(played.errors, expected, "{other}: {main}");
    }
}

#[test]
fn a_method_call_runs_the_function_of_its_own_file() {
    plays(&with_own("show", "  A {g.boost()} {show()}"), "A 4 x!?");
    plays(
        &with_own(
            "show",
            "  ~ let k = g.boost()\n  ~ let j = boost(g)\n  A {k + 1} {j + 1} {show()}",
        ),
        "A 5 5 x!?",
    );
    plays(
        &with_own("show", "  ~ g.hurt()\n  ~ hurt(g)\n  A {g.hp}"),
        "A 1",
    );
}

#[test]
fn a_field_has_the_type_it_has_in_its_own_file() {
    plays(
        &with_own("show", "  ~ g.hp = 4\n  A {g.hp} {show()}"),
        "A 4 x!?",
    );
    fails(
        &with_own("show", "  ~ g.hp = \"no\"\n  A {show()}"),
        &["E063 `g.hp` has type `string` but its declared type is `int`"],
    );
}
