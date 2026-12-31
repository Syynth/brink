//! Diverting to a target held in a variable, and field reads of a temp:
//! #3761, #3762, #3775, #3776 and #3777.
//!
//! - a divert to a temp has to come after its declaration (`E024`), in the
//!   same knot or stitch (`E194`), and inside its block (`E082`);
//! - `->-> x` goes where `x` says, and passes `ref` arguments by reference;
//! - `-> x` as a value is refused when `x` is a variable (`E024`);
//! - `p.n` ahead of `~ temp p` warns the way `p` does (`E193`).
//!
//! The programs that ink accepts print what inkjs prints for them.

#![allow(clippy::expect_used)]

use std::collections::HashMap;

use brink_compiler::LintLevel;
use brink_compiler::{
    AnalysisOptions, CompileError, CompileOutput, DiagnosticCode, Dialect, Severity,
};
use brink_runtime::{DotNetRng, Step, Story};

const FOO: &str = "=== foo ===\nFoo.\n-> END\n";
const BAG: &str = "STRUCT Bag = #{\n  n: int\n}\n";

fn compile(source: &str, dialect: Dialect) -> Result<CompileOutput, CompileError> {
    let files: HashMap<&str, &str> = HashMap::from([("main.ink", source)]);
    let options = AnalysisOptions {
        dialect,
        ..AnalysisOptions::default()
    };
    brink_compiler::compile_with_options(
        "main.ink",
        |path| {
            files
                .get(path)
                .map(|s| (*s).to_owned())
                .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, path.to_owned()))
        },
        options,
    )
}

fn errors(source: &str, dialect: Dialect) -> Vec<(DiagnosticCode, String)> {
    let Err(err) = compile(source, dialect) else {
        return Vec::new();
    };
    let CompileError::Diagnostics(diagnostics) = err else {
        return vec![(DiagnosticCode::E001, format!("not a diagnostic: {err:?}"))];
    };
    diagnostics
        .iter()
        .filter(|d| d.severity == Severity::Error)
        .map(|d| (d.code, d.message.clone()))
        .collect()
}

fn play(source: &str) -> String {
    play_output(&compile(source, Dialect::StrictInk).expect("compiles"))
}

fn play_output(output: &CompileOutput) -> String {
    let (program, line_tables) = brink_runtime::link(&output.data).expect("links");
    let mut story = Story::<DotNetRng>::new(std::sync::Arc::new(program), line_tables);
    let mut out = String::new();
    for _ in 0..100 {
        match story.continue_single().expect("plays") {
            Step::Line(line) => out.push_str(&line.text),
            _ => break,
        }
    }
    out
}

#[test]
fn a_divert_ahead_of_the_temp_is_an_error() {
    let decl = "~ temp x = -> foo";
    for (name, story) in [
        ("divert", format!("-> k\n=== k ===\n-> x\n{decl}\n-> END\n")),
        (
            "tunnel",
            format!("-> k\n=== k ===\n-> x ->\n{decl}\n-> END\n"),
        ),
        ("thread", format!("-> k\n=== k ===\n<- x\n{decl}\n-> END\n")),
        (
            "tunnel return",
            format!("-> k ->\n-> END\n=== k ===\n->-> x\n{decl}\n-> END\n"),
        ),
        (
            "conditional",
            format!("-> k\n=== k ===\n{{true: -> x}}\n{decl}\n-> END\n"),
        ),
        ("before the first knot", format!("-> x\n{decl}\n-> END\n")),
        (
            "stitch",
            format!("-> k.s\n=== k ===\n= s\n-> x\n{decl}\n-> END\n"),
        ),
    ] {
        for dialect in [Dialect::StrictInk, Dialect::Brink] {
            let found = errors(&format!("{story}{FOO}"), dialect);
            assert!(
                matches!(found.as_slice(), [(DiagnosticCode::E024, m)] if m.contains("declared further down")),
                "{name}: {found:?}"
            );
        }
    }
}

#[test]
fn a_divert_from_a_stitch_to_the_knots_temp_is_an_error() {
    for divert in ["-> x", "-> x ->\n-> END", "<- x\n-> END", "->-> x"] {
        let source = format!("-> k\n=== k ===\n~ temp x = -> foo\n-> s\n= s\n{divert}\n{FOO}");
        let found = errors(&source, Dialect::StrictInk);
        assert!(
            matches!(found.as_slice(), [(DiagnosticCode::E194, m)] if m.contains("Divert target not found")),
            "{divert}: {found:?}"
        );
    }
}

/// `E194` can be turned down, and then the divert uses the knot's temp.
#[test]
fn an_allowed_divert_to_the_knots_temp_plays() {
    let source = format!("-> k\n=== k ===\n~ temp x = -> foo\n-> s\n= s\n-> x\n{FOO}");
    let mut options = AnalysisOptions::default();
    let allow = std::iter::once(("E194".to_owned(), LintLevel::Allow)).collect();
    let warnings = options.apply_lint_overrides(&allow, None);
    assert!(warnings.is_empty(), "{warnings:?}");
    let output = brink_compiler::compile_with_options("main.ink", |_| Ok(source.clone()), options)
        .expect("compiles");
    assert_eq!(play_output(&output), "Foo.\n");
}

#[test]
fn a_divert_outside_the_temps_block_is_an_error() {
    let block = "~ {\n  temp x = to\n}";
    for divert in ["-> x", "-> x ->", "<- x", "->-> x"] {
        for body in [
            format!("{block}\n{divert}\n-> END\n"),
            format!("{divert}\n{block}\n-> END\n"),
        ] {
            let source = format!("VAR to = -> foo\n-> k\n=== k ===\n{body}{FOO}");
            let codes: Vec<_> = errors(&source, Dialect::Brink)
                .into_iter()
                .map(|(code, _)| code)
                .collect();
            assert_eq!(codes, [DiagnosticCode::E082], "{source}");
        }
    }
}

#[test]
fn a_divert_after_the_temp_goes_where_it_says() {
    for story in [
        "-> k\n=== k ===\n~ temp x = -> foo\n-> x\n",
        "-> k\n=== k ===\n{true:\n  ~ temp x = -> foo\n}\n-> x\n",
        "-> k(-> foo)\n=== k(-> x) ===\n-> x\n",
    ] {
        assert_eq!(play(&format!("{story}{FOO}")), "Foo.\n", "{story}");
    }
}

#[test]
fn a_tunnel_return_goes_where_the_variable_says() {
    for story in [
        "-> k ->\n-> END\n=== k ===\n~ temp x = -> foo\n->-> x\n",
        "-> k(-> foo) ->\n-> END\n=== k(-> x) ===\n->-> x\n",
        "VAR x = -> foo\n-> k ->\n-> END\n=== k ===\n->-> x\n",
        "CONST x = -> foo\n-> k ->\n-> END\n=== k ===\n->-> x\n",
        "-> k ->\n-> END\n=== k ===\n->-> foo\n",
    ] {
        assert_eq!(play(&format!("{story}{FOO}")), "Foo.\n", "{story}");
    }
    assert_eq!(
        play(
            "VAR x = -> foo\n-> k ->\n-> END\n=== k ===\n->-> x(3)\n\
             === foo(n) ===\nFoo {n}.\n-> END\n"
        ),
        "Foo 3.\n"
    );
}

#[test]
fn a_tunnel_return_passes_ref_arguments_by_reference() {
    assert_eq!(
        play(
            "VAR y = 1\n-> k ->\n-> END\n=== k ===\n->-> t(y)\n\
             === t(ref z) ===\n~ z = z + 1\nz {z} y {y}\n-> END\n"
        ),
        "z 2 y 2\n"
    );
    // The tunnel's own temp is gone by then, so its value is passed.
    assert_eq!(
        play(
            "-> k ->\n-> END\n=== k ===\n~ temp y = 1\n->-> t(y)\n\
             === t(ref z) ===\n~ z = z + 1\nz {z}\n-> END\n"
        ),
        "z 2\n"
    );
}

#[test]
fn an_arrow_before_a_variable_is_not_a_value() {
    let knot = "=== k ===\n~ temp x = -> foo\n";
    for (name, story) in [
        ("temp", format!("-> k\n{knot}~ temp y = -> x\n-> y\n")),
        (
            "argument",
            format!("-> k\n{knot}-> m(-> x)\n=== m(-> z) ===\n-> z\n"),
        ),
        (
            "comparison",
            format!("-> k\n{knot}{{x == -> x: same}}\n-> END\n"),
        ),
        (
            "TURNS_SINCE",
            format!("-> k\n{knot}{{TURNS_SINCE(-> x)}}\n-> END\n"),
        ),
        (
            "tunnel return argument",
            format!("-> k ->\n{knot}->-> m(-> x)\n=== m(-> z) ===\n-> z\n"),
        ),
        (
            "parameter",
            "-> k(-> foo)\n=== k(-> x) ===\n~ temp y = -> x\n-> y\n".to_owned(),
        ),
        (
            "VAR",
            "VAR x = -> foo\n-> k\n=== k ===\n~ temp y = -> x\n-> y\n".to_owned(),
        ),
        (
            "VAR initializer",
            "VAR x = -> foo\nVAR y = -> x\n-> y\n".to_owned(),
        ),
    ] {
        let found = errors(&format!("{story}{FOO}"), Dialect::StrictInk);
        assert!(
            matches!(found.as_slice(), [(DiagnosticCode::E024, m)] if m.contains("`x` is a variable")),
            "{name}: {found:?}"
        );
    }
}

#[test]
fn a_field_of_a_temp_ahead_of_its_declaration_warns() {
    let decl = "~ temp p: Bag = Bag#{n: 1}";
    let warned = |body: &str| -> usize {
        let source = format!("{BAG}-> k\n=== k ===\n{body}\n-> END\n");
        compile(&source, Dialect::Brink)
            .expect("a warning, not an error")
            .warnings
            .iter()
            .filter(|d| d.code == DiagnosticCode::E193)
            .count()
    };
    assert_eq!(warned(&format!("{{p.n}}\n{decl}")), 1);
    assert_eq!(warned(&format!("~ p.n = 2\n{decl}")), 1);
    assert_eq!(warned(&format!("{decl}\n~ p.n = 2\n{{p.n}}")), 0);

    let source = format!("{BAG}-> k\n=== k ===\n{decl}\n-> s\n= s\n{{p.n}}\n-> END\n");
    let found = errors(&source, Dialect::Brink);
    assert!(
        matches!(found.as_slice(), [(DiagnosticCode::E194, _)]),
        "{found:?}"
    );
}

/// `t.x` is the label's visit count here, not a field of the temp `t`.
#[test]
fn a_dotted_knot_path_is_not_a_field_of_a_temp() {
    let output = compile(
        "-> k\n=== k ===\n{t.x}\n~ temp t = 1\n{t}\n-> END\n=== t ===\nT.\n- (x) X.\n-> END\n",
        Dialect::Brink,
    )
    .expect("compiles");
    let codes: Vec<_> = output.warnings.iter().map(|d| d.code).collect();
    assert!(!codes.contains(&DiagnosticCode::E193), "{codes:?}");
}
