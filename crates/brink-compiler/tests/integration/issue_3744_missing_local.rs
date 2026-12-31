//! #3744: a local with no slot in the current frame is a compile error.
//!
//! Lowering used to answer that miss with an unregistered global id, a
//! `null`, or no statement at all, so the program compiled clean and then
//! faulted (or quietly printed the wrong thing) at runtime.
//!
//! Three groups:
//!
//! 1. author mistakes: a block-scoped local used before its declaration, or
//!    a lambda's own local used outside the lambda. Both are `E082`;
//! 2. one mistake is one error, for a local a lambda cannot capture (`E158`);
//! 3. every capture shape still runs. A read the capture scan misses is an
//!    `E060` compile error, so a gap in the scan fails here. The miss itself
//!    cannot be written as a program: `brink-ir`'s `lir::lower::lambda`
//!    tests force it.

#![allow(clippy::expect_used)]

use std::sync::atomic::{AtomicU32, Ordering};

use brink_compiler::{AnalysisOptions, CompileError, DiagnosticCode, Dialect};
use brink_runtime::{DotNetRng, Step, Story};

const NATIVE_PRELUDE: &str = "\
struct Bag {
  n: int,
  items: Array<int>,
}
fn bump(ref r: int) {
  r = r + 1;
}
fn total(b: Bag): int {
  return b.n;
}
";

/// Compile one file. A `.brink` entry is found by walking a real directory,
/// so both surfaces go through one.
fn compile(entry: &str, source: &str) -> Result<brink_compiler::CompileOutput, CompileError> {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let dir = std::env::temp_dir().join(format!(
        "brink-issue-3744-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&dir).expect("create the fixture directory");
    let path = dir.join(entry);
    std::fs::write(&path, source).expect("write the fixture");
    // Only `.ink` has to ask for brink's additions, and asking also turns on
    // strict types. `.brink` always has both.
    let mut options = AnalysisOptions::default();
    if entry == "main.ink" {
        options.dialect = Dialect::Brink;
    }
    let result = brink_compiler::compile_path_with_options(&path, options);
    std::fs::remove_dir_all(&dir).expect("remove the fixture directory");
    result
}

/// `body` can start with the type that `t` returns and `::`. Only a program that
/// should compile needs it.
fn native(body: &str) -> String {
    let (ret, body) = match body.split_once("::") {
        Some((ret, body)) => (format!(": {ret}"), body),
        None => (String::new(), body),
    };
    format!(
        "{NATIVE_PRELUDE}fn t(){ret} {{\n{body}\n}}\nflow main() {{\n  Out: {{t()}} -> END\n}}\n"
    )
}

/// Every error `source` is refused with, as `(code, message)`. Types are strict
/// here, but a value that has no type because of the mistake is no error of its
/// own (#3877).
fn errors(entry: &str, source: &str) -> Vec<(DiagnosticCode, String)> {
    let result = compile(entry, source);
    assert!(result.is_err(), "expected a compile error for:\n{source}");
    let err = result.expect_err("just asserted above");
    assert!(
        matches!(err, CompileError::Diagnostics(_)),
        "expected diagnostics, got {err:?}"
    );
    let CompileError::Diagnostics(diagnostics) = err else {
        return Vec::new();
    };
    diagnostics
        .into_iter()
        .filter(|d| d.code.severity() == brink_compiler::Severity::Error)
        .map(|d| (d.code, d.message))
        .collect()
}

/// Exactly one error, with this code, naming `name`.
fn assert_one_error(label: &str, body: &str, code: DiagnosticCode, name: &str) -> String {
    let found = errors("main.brink", &native(body));
    assert_eq!(found.len(), 1, "{label}: expected one error, got {found:?}");
    let (found_code, message) = &found[0];
    assert_eq!(*found_code, code, "{label}: {message}");
    assert!(
        message.contains(&format!("`{name}`")),
        "{label}: must name `{name}`: {message}"
    );
    message.clone()
}

fn play_native(label: &str, body: &str) -> String {
    let source = native(body);
    let result = compile("main.brink", &source);
    assert!(result.is_ok(), "{label}: {:?}", result.err());
    let data = result.expect("just asserted above").data;
    let (program, line_tables) = brink_runtime::link(&data).expect("links");
    let mut story = Story::<DotNetRng>::new(std::sync::Arc::new(program), line_tables);
    let steps = story.continue_maximally();
    assert!(steps.is_ok(), "{label}: {:?}", steps.err());
    let mut out = String::new();
    for step in steps.expect("just asserted above") {
        if let Step::Line(line) = step {
            out.push_str(&line.text);
        }
    }
    out.trim().to_owned()
}

// ── 1. Author mistakes: E082 ────────────────────────────────────────────

const BAG: &str = "let p = Bag { n: 1, items: [1] };";

#[test]
fn a_native_local_used_before_its_let_is_e082() {
    let early_p = |statement: &str| format!("{statement}\n{BAG}\nreturn p.n;");
    let cases = [
        ("read", "let a = w;\nlet w = 9;\nreturn a;".to_owned(), "w"),
        ("own initializer", "let w = w;\nreturn w;".to_owned(), "w"),
        (
            "interpolation",
            "let a = \"v{w}\";\nlet w = 9;\nreturn a;".to_owned(),
            "w",
        ),
        (
            "nested block",
            "if true {\nlet a = w;\nlet w = 2;\nreturn a;\n}\nreturn 0;".to_owned(),
            "w",
        ),
        (
            "ref argument",
            "bump(w);\nlet w = 9;\nreturn w;".to_owned(),
            "w",
        ),
        (
            "assignment",
            "w = 3;\nlet w = 9;\nreturn w;".to_owned(),
            "w",
        ),
        (
            "mutator",
            "push(w, 1);\nlet w = [9];\nreturn w;".to_owned(),
            "w",
        ),
        ("field read", early_p("let a = p.n;"), "p"),
        ("field write", early_p("p.n = 5;"), "p"),
        ("field mutator", early_p("push(p.items, 5);"), "p"),
        ("field ref argument", early_p("p.n.bump();"), "p"),
        ("method receiver", early_p("let a = p.total();"), "p"),
    ];
    for (label, body, name) in cases {
        let message = assert_one_error(label, &body, DiagnosticCode::E082, name);
        assert!(
            message.contains("before its declaration"),
            "{label}: {message}"
        );
    }
}

#[test]
fn an_ink_block_temp_used_before_its_declaration_is_e082() {
    let cases = [
        ("read", "~ {\n  temp a = w\n  temp w = 9\n  g = a\n}"),
        ("assignment", "~ {\n  w = 3\n  temp w = 9\n  g = w\n}"),
        ("ref argument", "~ {\n  bump(w)\n  temp w = 9\n  g = w\n}"),
    ];
    for (label, body) in cases {
        let source = format!(
            "VAR g = 0\n-> k\n=== k ===\n{body}\nOut: {{g}}\n-> END\n\
             === function bump(ref r) ===\n~ r = r + 1\n"
        );
        let found = errors("main.ink", &source);
        assert_eq!(found.len(), 1, "{label}: {found:?}");
        assert_eq!(found[0].0, DiagnosticCode::E082, "{label}: {found:?}");
        assert!(
            found[0].1.contains("`w` is used before its declaration"),
            "{label}: {found:?}"
        );
    }
}

/// The example from #3877, and other values that have no type because of the
/// mistake.
#[test]
fn a_value_without_a_type_is_not_a_second_error() {
    let assert = |body: &str, code| assert_one_error(body, body, code, "w");
    for body in [
        "let a = w;\nlet b = [a];\nlet w = 9;\nreturn b;",
        "if true { let w = \"s\"; }\nlet a = w;\nreturn a + 1;",
        "if true { let w = 1; }\nw = \"s\";\nreturn 1;",
        "let a = w(1);\nlet w = |x: int| x;\nreturn a;",
    ] {
        assert(body, DiagnosticCode::E082);
    }
    assert(
        "let w = |x| {\nif x <= 0 { return 0; }\nreturn w(x - 1) + 1;\n};\nreturn w(3);",
        DiagnosticCode::E158,
    );
}

#[test]
fn a_local_a_lambda_declares_later_in_its_own_body_is_e082() {
    for (label, body, name) in [
        (
            "read",
            "let f = |x| { let a = w; let w = 9; a };\nreturn f(1);",
            "w",
        ),
        (
            "field read",
            "let f = |x| { let a = p.n; let p = Bag { n: 1, items: [1] }; a };\nreturn f(1);",
            "p",
        ),
    ] {
        let message = assert_one_error(label, body, DiagnosticCode::E082, name);
        assert!(
            message.contains("before its declaration"),
            "{label}: {message}"
        );
    }
}

#[test]
fn a_lambdas_own_local_used_outside_it_is_e082() {
    for (label, body, name) in [
        (
            "parameter",
            "let f = |q| q + 1;\nlet a = f(1);\nreturn q;",
            "q",
        ),
        (
            "let",
            "let f = |x| { let m = 1; m + x };\nlet a = f(1);\nreturn m;",
            "m",
        ),
        ("write", "let f = |q| q + 1;\nq = 3;\nreturn f(1);", "q"),
        ("call", "let f = |q| q + 1;\nreturn q(1);", "q"),
        (
            "nested",
            "let f = |x| { let g = |q| q; g(x) + q };\nreturn f(1);",
            "q",
        ),
    ] {
        let message = assert_one_error(label, body, DiagnosticCode::E082, name);
        assert!(message.contains("inside a lambda"), "{label}: {message}");
    }
}

// ── 2. One mistake, one error: E158 ─────────────────────────────────────

#[test]
fn an_uncapturable_local_is_reported_once() {
    for (label, body, name) in [
        ("self read", "let f = |x| f;\nreturn f(1);", "f"),
        ("self call", "let f = |x| f(x);\nreturn f(1);", "f"),
        (
            "read twice",
            "let f = |x| w + w;\nlet w = 1;\nreturn f(1);",
            "w",
        ),
        (
            "nested lambda",
            "let f = |x| { let g = |y| y + w; g(x) };\nlet w = 1;\nreturn f(1);",
            "w",
        ),
        (
            "sibling parameter",
            "let f = |q| q + 1;\nlet h = |x| q + x;\nreturn h(1);",
            "q",
        ),
        (
            "interpolation",
            "let f = |x| \"v{w}\";\nlet w = 1;\nreturn f(1);",
            "w",
        ),
    ] {
        assert_one_error(label, body, DiagnosticCode::E158, name);
    }
}

// ── 3. Every capture shape runs ─────────────────────────────────────────

/// `body` runs with `v`, `s`, `xs`, `p` and `add` captured from `let`s, then
/// again with the same names captured from an enclosing function's
/// parameters. Lowering answered the two kinds of miss differently.
fn assert_capture(label: &str, lambda: &str, ret: &str, expected: &str) {
    let lambda = lambda.replacen("|x: int|", &format!("|x: int|: {ret}"), 1);
    let values = "7, \"hi\", [1, 2], Bag { n: 3, items: [4, 5] }, |a: int, b: int|: int a + b";
    let from_lets = format!(
        "{ret}::let v = 7;\nlet s = \"hi\";\nlet xs = [1, 2];\n\
         let p = Bag {{ n: 3, items: [4, 5] }};\nlet add = |a: int, b: int|: int a + b;\n\
         let f = {lambda};\nreturn f(1);"
    );
    assert_eq!(
        play_native(label, &from_lets),
        format!("Out: {expected}"),
        "{label}, captured from `let`s"
    );
    let from_params = format!(
        "{ret}::return inner({values});\n}}\n\
         fn inner(v: int, s: string, xs: Array<int>, p: Bag, add: fn(int, int): int): {ret} {{\n\
         let f = {lambda};\nreturn f(1);"
    );
    assert_eq!(
        play_native(label, &from_params),
        format!("Out: {expected}"),
        "{label}, captured from parameters"
    );
}

#[test]
fn every_capture_shape_runs() {
    for (label, lambda, ret, expected) in [
        ("bare read", "|x: int| v", "int", "7"),
        ("operand", "|x: int| x + v", "int", "8"),
        ("negation", "|x: int| -v", "int", "-7"),
        ("interpolation", "|x: int| \"{v}-{s}\"", "string", "7-hi"),
        ("array literal", "|x: int| [x, v]", "Array<int>", "[1, 7]"),
        (
            "struct literal",
            "|x: int| { let b = Bag { n: v, items: [x] }; b.n }",
            "int",
            "7",
        ),
        ("field read", "|x: int| p.n", "int", "3"),
        ("call argument", "|x: int| add(x, v)", "int", "8"),
        ("callee", "|x: int| add(x, x)", "int", "2"),
        ("method receiver", "|x: int| p.total()", "int", "3"),
        (
            "let initializer",
            "|x: int| { let y: int = v; y + x }",
            "int",
            "8",
        ),
        (
            "if condition",
            "|x: int| { if v > 3 { return 1; } return 0; }",
            "int",
            "1",
        ),
        (
            "if body",
            "|x: int| { if x > 0 { return v; } return 0; }",
            "int",
            "7",
        ),
        (
            "else body",
            "|x: int| { if x > 5 { return 0; } else { return v; } }",
            "int",
            "7",
        ),
        (
            "else-if condition",
            "|x: int| { if x > 5 { return 0; } else if v > 3 { return 2; } return 1; }",
            "int",
            "2",
        ),
        (
            "while condition",
            "|x: int| { let i = 0; while i < v { i = i + 1; } i }",
            "int",
            "7",
        ),
        (
            "while body",
            "|x: int| { let i = 0; while i < 1 { i = i + v; } i }",
            "int",
            "7",
        ),
        (
            "for iterable",
            "|x: int| { let t = 0; for y in xs { t = t + y; } t }",
            "int",
            "3",
        ),
        (
            "for body",
            "|x: int| { let t = 0; for y in xs { t = t + v; } t }",
            "int",
            "14",
        ),
        (
            "assigned value",
            "|x: int| { let y: int = 0; y = v; y }",
            "int",
            "7",
        ),
        (
            "nested lambda",
            "|x: int| { let g = |y: int|: int y + v; g(x) }",
            "int",
            "8",
        ),
        (
            "shadowed after a read",
            "|x: int| { let v: int = v + 1; v }",
            "int",
            "8",
        ),
    ] {
        assert_capture(label, lambda, ret, expected);
    }
}
