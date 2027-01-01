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
    let compiled = product.map_or_default(|p| errors(&p.errors));
    assert_eq!(panel, compiled, "{main}");

    let story = product.and_then(|p| p.story.as_ref());
    Played {
        text: story.map_or_default(|data| run(data)),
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

#[test]
fn the_struct_of_another_file_is_a_type_of_its_own() {
    fails(
        &with_own("h, show", "  ~ g = h\n  A {show()}"),
        &["E063 `g` has type `story::OTHER::Guest` but its declared type is `story::main::Guest`"],
    );
    fails(
        &with_own("h, show", "  A {hit(h)} {show()}"),
        &[
            "E063 argument 1 of call to `hit` has type `story::OTHER::Guest` but its known type expects `story::main::Guest`",
        ],
    );
    fails(
        &with_own("make, show", "  ~ let k: Guest = make()\n  A {show()}"),
        &["E063 `k` has type `story::OTHER::Guest` but its declared type is `story::main::Guest`"],
    );
    // The same struct, by way of a value, a function and a literal.
    plays(
        &with_own(
            "show",
            "  ~ let k = Guest { hp: 4 }\n  ~ k.hp = 5\n  ~ g = k\n  A {hit(g)} {show()}",
        ),
        "A 5 x!?",
    );
}

#[test]
fn a_value_from_another_file_keeps_its_own_fields() {
    plays(
        &with_own(
            "h, show",
            "  ~ h.bed = 7\n  ~ h.hp = \"y\"\n  A {h.bed} {show()}",
        ),
        "A 7 y!?",
    );
    plays(
        &with_own(
            "make",
            "  ~ let k = make()\n  ~ k.bed = 7\n  A {k.bed} {k.hp}",
        ),
        "A 7 m",
    );
    fails(
        &with_own("h, show", "  ~ h.hp = 7\n  A {show()}"),
        &["E063 `h.hp` has type `int` but its declared type is `string`"],
    );
    fails(
        &with_own("h, show", "  ~ g.bed = 7\n  A {show()}"),
        &["E185 path names a field that the value does not have: `Guest` has no field `bed`"],
    );
}

#[test]
fn a_struct_can_be_imported_under_another_name() {
    let own = |body: &str| with_own("Guest as Other, h, make, show", body);
    plays(
        &own("  ~ let k: Other = make()\n  ~ k.bed = 7\n  A {k.bed} {k.hp}"),
        "A 7 m",
    );
    plays(
        &own("  ~ let k = Other { hp: \"n\", bed: 1 }\n  ~ k.hp = \"o\"\n  ~ h = k\n  A {show()}"),
        "A o!?",
    );
    let uses = "fn count(x: Other): int { return x.bed; }\n\
                fn all(x: Array<Other>): int { return x.len(); }\n\
                struct Room { guest: Other, own: Guest }\n\
                var r = Room { guest: Other { hp: \"r\", bed: 6 }, own: Guest { hp: 2 } }\n\
                var v: Other = Other { hp: \"v\", bed: 8 }\n";
    plays(
        &(own("  A {count(h)} {h.count()} {all([h])} {r.guest.bed} {r.own.hp} {v.bed}") + uses),
        "A 2 2 1 6 2 8",
    );
    fails(
        &own("  ~ let k: Other = g\n  A {show()}"),
        &["E063 `k` has type `story::main::Guest` but its declared type is `story::OTHER::Guest`"],
    );
}

/// A file without a `Guest` of its own sees the one that it imports.
#[test]
fn an_imported_struct_is_the_one_of_its_file() {
    let main = "use story::OTHER::{Guest, boost, h, show};\n\
                fn name(x: Guest): string { return x.hp; }\n\
                flow main() {\n  ~ h.hp = \"z\"\n  ~ let k = Guest { hp: \"k\", bed: 1 }\n  \
                A {name(h)} {h.boost()} {k.boost()} {show()}\n  -> END\n}\n";
    plays(main, "A z z! k! z!?");
}

/// Every message that compares two types says which is which.
#[test]
fn messages_name_the_module_when_the_names_are_the_same() {
    let fails_in_body = |body: &str, error: &str| {
        fails(
            &with_own("h, make, show", &format!("{body}\n  A {{show()}}")),
            &[error],
        );
    };
    fails_in_body(
        "  ~ let a = [g]\n  ~ a.push(h)",
        "E063 argument 2 of call to `push` has type `story::OTHER::Guest` but has to be \
         `story::main::Guest`",
    );
    fails_in_body(
        "  ~ let a: Array<Guest> = [h]",
        "E063 `a` has type `Array<story::OTHER::Guest>` but its declared type is \
         `Array<story::main::Guest>`",
    );
    fails_in_body(
        "  ~ let f = hit\n  A {f(h)}",
        "E063 argument 1 of call through `f` has type `story::OTHER::Guest` but its known type \
         expects `story::main::Guest`",
    );
    fails_in_body(
        "  A {h.hit()}",
        "E063 argument 1 of call to `hit` has type `story::OTHER::Guest` but its known type \
         expects `story::main::Guest`",
    );
    let with_declaration = |declaration: &str, error: &str| {
        let main = with_own("Guest as Other, h, make, show", "  A {show()}") + declaration;
        fails(&main, &[error]);
    };
    with_declaration(
        "fn same(x: Guest): Other { return x; }\n",
        "E063 annotated type `story::OTHER::Guest` disagrees with the type inferred from usage \
         (`story::main::Guest`)",
    );
    with_declaration(
        "var v: Guest = Other { hp: \"v\", bed: 1 }\n",
        "E063 `v`'s declared type `story::main::Guest` disagrees with its initializer's type \
         (`story::OTHER::Guest`)",
    );
}
