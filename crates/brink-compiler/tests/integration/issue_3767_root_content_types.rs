//! #3767: strict typing checks content before an ink file's first knot.
//!
//! A real compile never inferred that content, so a type mistake there passed
//! silently. Each story here is compiled twice, once with its body at the top
//! of the file and once in a knot, and both must report the same.

#![allow(clippy::expect_used)]

use std::sync::Arc;

use brink_compiler::{CompileError, CompileOutput, Dialect, OptionOverrides, Severity, TypePolicy};
use brink_runtime::{DotNetRng, Step, Story};

const DECLS: &str = "\
STRUCT Bag = #{
  n: int,
  s: string
}
VAR g: int = 0
VAR p: Bag = Bag#{n: 1, s: \"a\"}
VAR a: Array<int> = #[1]
VAR m: Map<string, int> = #{\"a\": 1}
EXTERNAL ext(x)
";

const KNOTS: &str = "\
=== function f(x: int): int ===
~ return x
=== function v() ===
~ g = 1
=== function bump(ref x: int) ===
~ x = x + 1
";

fn compile(source: &str, types: TypePolicy) -> Result<CompileOutput, CompileError> {
    let options = OptionOverrides {
        dialect: Some(Dialect::Brink),
        types: Some(types),
        ..OptionOverrides::default()
    };
    brink_compiler::compile_with_options("main.ink", |_| Ok(source.to_owned()), options)
}

fn at_the_top(body: &str) -> String {
    format!("{DECLS}{body}\n-> END\n{KNOTS}")
}

fn in_a_knot(body: &str) -> String {
    format!("{DECLS}-> k\n=== k ===\n{body}\n-> END\n{KNOTS}")
}

/// The error codes, sorted, and empty when the story compiles.
fn errors(source: &str, types: TypePolicy) -> Vec<String> {
    let Err(error) = compile(source, types) else {
        return Vec::new();
    };
    let mut codes: Vec<String> = match &error {
        CompileError::Diagnostics(found) => found
            .iter()
            .filter(|d| d.severity == Severity::Error)
            .map(|d| format!("{:?}", d.code))
            .collect(),
        other => vec![other.to_string()],
    };
    codes.sort();
    codes
}

fn play(source: &str, types: TypePolicy) -> String {
    let result = compile(source, types);
    assert!(result.is_ok(), "{source}\n{:?}", result.err());
    let data = result.expect("just asserted above").data;
    let (program, line_tables) = brink_runtime::link(&data).expect("links");
    let mut story = Story::<DotNetRng>::new(Arc::new(program), line_tables);
    let mut text = String::new();
    for _ in 0..50 {
        match story.continue_single().expect("plays") {
            Step::Line(line) => text.push_str(&line.text),
            Step::Choices(_) => story.choose(0).expect("takes the choice"),
            Step::Done | Step::End | Step::Suspended => break,
        }
    }
    text
}

#[test]
fn a_mistake_at_the_top_is_the_same_error_as_in_a_knot() {
    let cases: &[(&str, &[&str])] = &[
        ("~ g = \"a\"", &["E063"]),
        ("~ g = #[1]", &["E063"]),
        ("~ f(\"a\")", &["E063"]),
        ("~ temp q: int = \"a\"\n{q}", &["E063"]),
        ("~ temp h = #fn(f)\n~ h(\"a\")", &["E063"]),
        ("~ p.n = \"a\"", &["E063"]),
        ("~ p.bogus = 1", &["E185"]),
        ("{p.bogus}", &["E185"]),
        ("~ temp q = #[1]\n{int(q)}", &["E078"]),
        (
            "~ temp q = \"s\"\n~ temp b = Bag#{n: q, s: \"x\"}\n{b.n}",
            &["E071"],
        ),
        ("~ temp n = 3\n~ temp r = 0..n\n{int(r)}", &["E117"]),
        ("~ remove(a, 0)", &["E149"]),
        ("~ temp z = ext(1)\n{z}", &["E065"]),
        ("~ temp z = 1\n~ z = \"a\"\n{z}", &["E066"]),
        ("~ temp q = #[1]\n{q + 1}", &["E063"]),
        ("~ temp z = v()\n{z}", &["E065", "E067"]),
        ("~ g = v()", &["E067"]),
        // Nested positions.
        ("* [c]\n  ~ g = \"a\"", &["E063"]),
        ("{g == 0:\n  ~ g = \"a\"\n}", &["E063"]),
        ("- (top)\n~ temp q = 1\n~ q = \"a\"\n{q}", &["E066"]),
        ("~ {\n  for x in a {\n    g = \"s\"\n  }\n}", &["E063"]),
    ];
    for (body, expected) in cases {
        for source in [in_a_knot(body), at_the_top(body)] {
            assert_eq!(errors(&source, TypePolicy::Strict), *expected, "{source}");
        }
        let gradual = errors(&at_the_top(body), TypePolicy::Gradual);
        assert!(gradual.is_empty(), "{body}: {gradual:?}");
    }
}

#[test]
fn a_correct_story_still_compiles_and_plays() {
    let cases = [
        ("~ temp q: float = 1\n{q}", "1\n"),
        ("~ temp q: Array<int> = #[]\n~ push(q, 1)\n{len(q)}", "1\n"),
        (
            "~ temp b = Bag#{n: 4, s: \"x\"}\n~ b.n = b.n + 1\n{b.n}{b.s}",
            "5x\n",
        ),
        ("~ temp h = #fn(f)\n{h(3)}", "3\n"),
        ("~ temp q = 1\n~ bump(q)\n{q}", "2\n"),
        ("~ temp q = 1\n* [c]\n  ~ temp r = q + 1\n  {r}", "2\n"),
        ("~ temp q = 1\n{q == 1: yes | no}", "yes\n"),
        (
            "~ {\n  temp t = 0\n  for x in a {\n    t = t + x\n  }\n  g = t\n}\n{g}",
            "1\n",
        ),
        ("~ temp q = #{\"a\": 1}\n{q[\"a\"]}", "1\n"),
    ];
    for (body, expected) in cases {
        for source in [in_a_knot(body), at_the_top(body)] {
            for types in [TypePolicy::Strict, TypePolicy::Gradual] {
                assert_eq!(play(&source, types), expected, "{types:?}\n{source}");
            }
        }
    }
}

/// A temp's type belongs to the body it is in.
#[test]
fn a_temp_at_the_top_is_not_seen_in_a_knot() {
    let source = "\
~ temp t = #[1]
{len(t)}
-> k
=== k ===
~ temp t = 2
{int(t)}
-> END
";
    assert_eq!(errors(source, TypePolicy::Strict), Vec::<String>::new());
}
