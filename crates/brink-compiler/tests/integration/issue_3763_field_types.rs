//! #3763 / #1924: reading a struct field has the field's declared type.
//!
//! `p.n` used to have the type of `p`, so under strict typing most ordinary
//! uses of a field were refused. Each valid story here compiles under strict
//! typing and prints what it prints under gradual typing. Each mistake gives
//! exactly one error.

#![allow(clippy::expect_used)]

use std::sync::atomic::{AtomicU32, Ordering};

use brink_compiler::{CompileError, DiagnosticCode, Dialect, OptionOverrides, TypePolicy};
use brink_runtime::{DotNetRng, Step, Story};

const NATIVE_PRELUDE: &str = r#"struct Pt {
  x: int,
}
struct Bag {
  n: int,
  s: string,
  f: float,
  items: Array<int>,
  pt: Pt,
  o: Option<int>,
}
var g = 0
var gs = ""
var gp = Pt { x: 7 }
fn mk(): Bag {
  return Bag { n: 1, s: "a", f: 1.5, items: [4, 5], pt: Pt { x: 9 }, o: some(2) };
}
fn takes(k: int): int {
  return k;
}
"#;

const INK_PRELUDE: &str = r#"STRUCT Pt = #{
  x: int
}
STRUCT Bag = #{
  n: int,
  s: string,
  f: float,
  items: Array<int>,
  pt: Pt,
  o: Option<int>
}
VAR g = 0
VAR gs = ""
VAR gp = Pt#{x: 7}
-> k
=== function mk(): Bag ===
~ return Bag#{n: 1, s: "a", f: 1.5, items: #[4, 5], pt: Pt#{x: 9}, o: some(2)}
=== function takes(k: int): int ===
~ return k
=== function bump(ref k: int) ===
~ k = k + 1
=== k ===
~ temp p: Bag = mk()
"#;

/// Compile one file. A `.brink` entry is found by walking a real directory,
/// so both surfaces go through one.
fn compile(
    entry: &str,
    source: &str,
    types: Option<TypePolicy>,
) -> Result<brink_compiler::CompileOutput, CompileError> {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let dir = std::env::temp_dir().join(format!(
        "brink-issue-3763-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&dir).expect("create the fixture directory");
    let path = dir.join(entry);
    std::fs::write(&path, source).expect("write the fixture");
    let options = OptionOverrides {
        dialect: Some(Dialect::Brink),
        types,
        ..OptionOverrides::default()
    };
    let result = brink_compiler::compile_path_with_options(&path, options);
    std::fs::remove_dir_all(&dir).expect("remove the fixture directory");
    result
}

/// `fn t(<params>): <ret> { <body> }`, called from `main` as `t(<args>)`.
fn native(params: &str, ret: &str, args: &str, body: &str) -> String {
    format!(
        "{NATIVE_PRELUDE}fn t({params}): {ret} {{\n{body}\n}}\n\
         flow main() {{\n  Out: {{t({args})}} -> END\n}}\n"
    )
}

fn native_local(ret: &str, body: &str) -> String {
    native("", ret, "", &format!("  let p = mk();\n  {body}"))
}

fn ink(body: &str) -> String {
    format!("{INK_PRELUDE}{body}\n-> END\n")
}

fn play(label: &str, entry: &str, source: &str, types: Option<TypePolicy>) -> String {
    let result = compile(entry, source, types);
    assert!(result.is_ok(), "{label} ({types:?}): {:?}", result.err());
    let data = result.expect("just asserted above").data;
    let (program, line_tables) = brink_runtime::link(&data).expect("links");
    let mut story = Story::<DotNetRng>::new(std::sync::Arc::new(program), line_tables);
    let steps = story.continue_maximally();
    assert!(steps.is_ok(), "{label} ({types:?}): {:?}", steps.err());
    let mut out = String::new();
    for step in steps.expect("just asserted above") {
        if let Step::Line(line) = step {
            out.push_str(line.text.trim_end());
            out.push('|');
        }
    }
    out
}

fn assert_plays(label: &str, entry: &str, source: &str, expected: &str) {
    // `.brink` refuses an explicit `gradual`; leaving the policy unset is what
    // skips strict typing there.
    let lenient = (entry == "main.ink").then_some(TypePolicy::Gradual);
    let gradual = play(label, entry, source, lenient);
    assert_eq!(gradual, expected, "{label}: not strict");
    let strict = play(label, entry, source, Some(TypePolicy::Strict));
    assert_eq!(strict, expected, "{label}: strict");
}

/// Every error `source` is refused with under strict typing.
fn strict_errors(entry: &str, source: &str) -> Vec<(DiagnosticCode, String)> {
    let result = compile(entry, source, Some(TypePolicy::Strict));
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
        .filter(|d| d.severity == brink_compiler::Severity::Error)
        .map(|d| (d.code, d.message))
        .collect()
}

fn assert_one_error(
    label: &str,
    entry: &str,
    source: &str,
    code: DiagnosticCode,
    mentions: &[&str],
) {
    let found = strict_errors(entry, source);
    assert_eq!(found.len(), 1, "{label}: expected one error, got {found:?}");
    let (found_code, message) = &found[0];
    assert_eq!(*found_code, code, "{label}: {message}");
    for text in mentions {
        assert!(message.contains(text), "{label}: no {text} in: {message}");
    }
}

#[test]
#[expect(clippy::too_many_lines, reason = "one table of cases")]
fn native_field_reads_have_the_field_type() {
    for (label, ret, body, expected) in [
        ("return", "int", "return p.n;", "Out: 1|"),
        (
            "assign to a global",
            "int",
            "g = p.n;\n  return g;",
            "Out: 1|",
        ),
        ("nested field", "int", "g = p.pt.x;\n  return g;", "Out: 9|"),
        (
            "a global's field",
            "int",
            "g = gp.x;\n  return g;",
            "Out: 7|",
        ),
        (
            "annotated let",
            "int",
            "let k: int = p.n;\n  return k;",
            "Out: 1|",
        ),
        ("plain let", "int", "let k = p.n;\n  return k;", "Out: 1|"),
        (
            "reassign a local",
            "int",
            "let k = 0;\n  k = p.n;\n  return k;",
            "Out: 1|",
        ),
        ("argument", "int", "return takes(p.n);", "Out: 1|"),
        ("arithmetic", "int", "return p.n + 1;", "Out: 2|"),
        (
            "arithmetic on a local",
            "int",
            "let k = 1;\n  return p.n + k;",
            "Out: 2|",
        ),
        (
            "float arithmetic",
            "float",
            "return p.f + 1.0;",
            "Out: 2.5|",
        ),
        ("string concat", "string", "return p.s + \"x\";", "Out: ax|"),
        (
            "string and int concat",
            "string",
            "return p.s + p.n;",
            "Out: a1|",
        ),
        ("negate", "int", "return -p.n;", "Out: -1|"),
        (
            "compound assign",
            "int",
            "g += p.n;\n  return g;",
            "Out: 1|",
        ),
        ("compare", "bool", "return p.n == 1;", "Out: true|"),
        (
            "construction field",
            "int",
            "let q = Pt { x: p.n };\n  return q.x;",
            "Out: 1|",
        ),
        (
            "every construction field",
            "int",
            "let q = Bag { n: p.n, s: p.s, f: p.f, items: p.items, pt: p.pt, o: p.o };\n  return q.pt.x;",
            "Out: 9|",
        ),
        (
            "write a field from a field",
            "int",
            "p.n = gp.x;\n  return p.n;",
            "Out: 7|",
        ),
        (
            "loop over a field",
            "int",
            "let t = 0;\n  for i in p.items {\n    t = t + i;\n  }\n  return t;",
            "Out: 9|",
        ),
        (
            "captured by a lambda",
            "int",
            "let f = |k| p.n + k;\n  return f(1);",
            "Out: 2|",
        ),
        (
            "a lambda's own param",
            "int",
            "let f = |q: Bag| q.n;\n  return f(p);",
            "Out: 1|",
        ),
    ] {
        assert_plays(label, "main.brink", &native_local(ret, body), expected);
    }
    assert_plays(
        "an annotated param",
        "main.brink",
        &native("p: Bag", "int", "mk()", "  g = p.n;\n  return g;"),
        "Out: 1|",
    );
}

#[test]
fn ink_field_reads_have_the_field_type() {
    for (label, body, expected) in [
        ("assign", "~ g = p.n\n{g}", "1|"),
        ("assign a string", "~ gs = p.s\n{gs}", "a|"),
        ("nested field", "~ g = p.pt.x\n{g}", "9|"),
        ("a global's field", "~ g = gp.x\n{g}", "7|"),
        ("annotated temp", "~ temp q: int = p.n\n{q}", "1|"),
        ("reassign a temp", "~ temp q = 0\n~ q = p.n\n{q}", "1|"),
        ("argument", "{takes(p.n)}", "1|"),
        ("ref argument", "~ bump(ref gp.x)\n{gp.x}", "8|"),
        ("array element", "~ temp a = #[p.n, 2]\n{a[0]}", "1|"),
        ("index a field", "~ g = p.items[0]\n{g}", "4|"),
        (
            "push onto a field",
            "~ push(p.items, 3)\n{p.items}",
            "[4, 5, 3]|",
        ),
        (
            "field after an index",
            "~ temp a = #[mk()]\n~ temp q = a[0].n\n{q}",
            "1|",
        ),
        (
            "nested field after an index",
            "~ temp a = #[mk()]\n~ temp q = a[0].pt.x\n{q}",
            "9|",
        ),
        ("int()", "~ g = int(p.n)\n{g}", "1|"),
        ("float()", "~ temp q = float(p.n)\n{q}", "1|"),
        ("block", "~ {\n  temp q = p.n + 1\n  g = q\n}\n{g}", "2|"),
        ("condition", "{p.n > 0: yes|no}", "yes|"),
    ] {
        assert_plays(label, "main.ink", &ink(body), expected);
    }
}

#[test]
fn a_field_of_the_wrong_type_is_refused() {
    let e063 = DiagnosticCode::E063;
    for (label, source) in [
        ("assign", native_local("int", "g = p.s;\n  return g;")),
        ("return", native_local("int", "return p.s;")),
        ("argument", native_local("int", "return takes(p.s);")),
        (
            "an annotated param",
            native("p: Bag", "int", "mk()", "  g = p.s;\n  return g;"),
        ),
    ] {
        assert_one_error(label, "main.brink", &source, e063, &["`string`", "`int`"]);
    }
    assert_one_error(
        "ink assign",
        "main.ink",
        &ink("~ gs = p.n\n{gs}"),
        e063,
        &["`string`", "`int`"],
    );
    assert_one_error(
        "construction field",
        "main.brink",
        &native_local("int", "let q = Pt { x: p.s };\n  return q.x;"),
        DiagnosticCode::E071,
        &["`string`", "`int`"],
    );
}

#[test]
fn a_native_read_of_an_undeclared_field_is_refused() {
    for (label, ret, body, shape) in [
        ("return", "int", "return p.bogus;", "Bag"),
        ("assign", "int", "g = p.bogus;\n  return g;", "Bag"),
        ("let", "int", "let z = p.bogus;\n  return z;", "Bag"),
        ("unused let", "int", "let z = p.bogus;\n  return 1;", "Bag"),
        ("compare", "bool", "return p.bogus == 1;", "Bag"),
        ("arithmetic", "int", "return p.bogus + 1;", "Bag"),
        ("argument", "int", "return takes(p.bogus);", "Bag"),
        ("nested", "int", "return p.pt.bogus;", "Pt"),
        ("a global's field", "int", "return gp.bogus;", "Pt"),
        (
            "construction field",
            "int",
            "let q = Pt { x: p.bogus };\n  return q.x;",
            "Bag",
        ),
        (
            "in a lambda",
            "int",
            "let f = |k| p.bogus + k;\n  return f(1);",
            "Bag",
        ),
        (
            "written and read",
            "int",
            "p.n = p.bogus;\n  return p.n;",
            "Bag",
        ),
    ] {
        assert_one_error(
            label,
            "main.brink",
            &native_local(ret, body),
            DiagnosticCode::E185,
            &[&format!("`{shape}` has no field `bogus`")],
        );
    }
    assert_one_error(
        "an annotated param",
        "main.brink",
        &native("p: Bag", "int", "mk()", "  return p.bogus;"),
        DiagnosticCode::E185,
        &["`Bag` has no field `bogus`"],
    );
}

#[test]
fn an_ink_read_of_an_undeclared_field_is_refused() {
    for (label, body) in [
        ("print", "{p.bogus}"),
        ("compare", "{p.bogus == 1: yes|no}"),
        ("assign", "~ g = p.bogus"),
        ("temp", "~ temp z = p.bogus\n{z}"),
        ("field after an index", "~ temp a = #[mk()]\n{a[0].bogus}"),
        ("push", "~ push(p.bogus, 1)"),
        ("choice", "+ {p.bogus > 1} go"),
        ("block", "~ {\n  temp q = p.bogus\n  g = q\n}"),
        (
            "index of a target",
            "~ temp a = #[1]\n~ a[p.bogus] = 2\n{a[0]}",
        ),
    ] {
        assert_one_error(
            label,
            "main.ink",
            &ink(body),
            DiagnosticCode::E185,
            &["`Bag` has no field `bogus`"],
        );
    }
}

/// A write, a `ref` argument and a method call each had their own report
/// before reads did, and keep it.
#[test]
fn an_undeclared_field_is_reported_once_wherever_it_is_used() {
    for (label, entry, source, code) in [
        (
            "write",
            "main.ink",
            ink("~ p.bogus = 1"),
            DiagnosticCode::E185,
        ),
        (
            "compound write",
            "main.ink",
            ink("~ p.bogus += 1"),
            DiagnosticCode::E185,
        ),
        (
            "ref argument",
            "main.ink",
            ink("~ bump(ref gp.bogus)"),
            DiagnosticCode::E098,
        ),
        (
            "method call",
            "main.brink",
            native_local("int", "return p.bogus(1);"),
            DiagnosticCode::E141,
        ),
    ] {
        assert_one_error(label, entry, &source, code, &["bogus"]);
    }
}

/// With nothing to say which struct a value is, or with the temp reassigned to
/// something unknown, there is no struct to check the name against.
#[test]
fn a_field_read_on_an_unknown_struct_reports_no_missing_field() {
    for (label, body) in [
        ("unannotated param", "{shown(p)}"),
        (
            "reassigned temp",
            "~ temp q = Pt#{x: 1}\n~ q = host()\n{q.bogus}",
        ),
    ] {
        let source = format!(
            "EXTERNAL host()\n{}\n=== function shown(v) ===\n~ return v.bogus\n",
            ink(body)
        );
        let found = strict_errors("main.ink", &source);
        assert!(
            found.iter().all(|(code, _)| *code != DiagnosticCode::E185),
            "{label}: {found:?}"
        );
    }
}
