//! What the checks after inference know about the variables that a lambda
//! declares. They used to know nothing, so `b.len()` on one was refused as a
//! call on something of an unknown type (`E142`).

#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::sync::atomic::{AtomicU32, Ordering};

use brink_compiler::{AnalysisOptions, CompileError, CompileOutput, TypePolicy};

/// Compiles and plays `body` as the body of a function that returns an `int`.
/// Gives what the story prints, or each error's code and what it points at.
fn run(body: &str) -> Result<String, Vec<(String, String)>> {
    run_with("", body)
}

pub(super) fn run_with(declarations: &str, body: &str) -> Result<String, Vec<(String, String)>> {
    let source = format!(
        "struct P {{\n  n: int,\n  items: Array<int>\n}}\n\
         fn dbl(x: int): int {{\n  return x * 2;\n}}\n\
         var ga = [1, 2]\n{declarations}\n\
         flow main() {{\n  {{t()}}\n  -> END\n}}\n\
         fn t(): int {{\n  {body}\n}}\n"
    );
    match compile(&source) {
        Ok(output) => Ok(play(&output)),
        Err(CompileError::Diagnostics(diags)) => Err(diags
            .iter()
            .filter(|d| d.severity == brink_ir::Severity::Error)
            .map(|d| {
                let at = &source[std::ops::Range::from(d.range)];
                (d.code.as_str().to_owned(), at.to_owned())
            })
            .collect()),
        Err(other) => Err(vec![(other.to_string(), String::new())]),
    }
}

fn compile(source: &str) -> Result<CompileOutput, CompileError> {
    static NEXT: AtomicU32 = AtomicU32::new(0);

    let options = AnalysisOptions {
        types: Some(TypePolicy::Strict),
        ..AnalysisOptions::default()
    };
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("brink-lambda-{}-{n}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let main = dir.join("main.brink");
    std::fs::write(&main, source).unwrap();
    let result = brink_compiler::compile_path_with_options(&main, options);
    std::fs::remove_dir_all(&dir).ok();
    result
}

fn play(output: &CompileOutput) -> String {
    let (program, tables) = brink_runtime::link(&output.data).expect("links");
    let mut story =
        brink_runtime::Story::<brink_runtime::DotNetRng>::new(std::sync::Arc::new(program), tables);
    let steps = story.continue_maximally().expect("plays");
    let lines = steps.iter().filter_map(|step| match step {
        brink_runtime::Step::Line(line) => Some(line.text.as_str()),
        _ => None,
    });
    lines.collect::<String>().trim().to_owned()
}

pub(super) fn error(code: &str, at: &str) -> Result<String, Vec<(String, String)>> {
    Err(vec![(code.to_owned(), at.to_owned())])
}

#[test]
fn a_method_call_on_a_lambdas_own_variable() {
    for (lambda, prints) in [
        ("{ let b: Array<int> = [1]; b.len() }", "1"),
        ("{ let b = [1, x]; b.len() }", "2"),
        ("{ let b: Array<int> = []; b.len() }", "0"),
        ("{ let b = [1]; b.push(x); b.len() }", "2"),
        ("{ let b = ga; b.len() }", "2"),
        ("{ let y = dbl(x); y.dbl() }", "20"),
        ("{ let p = P { n: 1, items: [1] }; p.items.len() }", "1"),
        ("{ let n = 0; for q in [1, 2] { n = n + q.dbl(); } n }", "6"),
        (
            "{ let n = 0; while n < 3 { let q = [n]; n = n + q.len(); } n }",
            "3",
        ),
        ("{ if first([[1]]) as q { return q.len(); } 0 }", "1"),
        ("{ let b = first([x]); b or 3 }", "5"),
    ] {
        let got = run(&format!("let f = |x: int|: int {lambda};\n  return f(5);"));
        assert_eq!(got.as_deref(), Ok(prints), "{lambda}");
    }
}

#[test]
fn lambdas_in_lambdas_and_hidden_names() {
    for (body, prints) in [
        // Declared in the inner one, and in the outer one.
        (
            "let f = |x: int|: int { let h = |y: int|: int { let b = [1]; b.len() }; h(x) };\n  \
             return f(5);",
            "1",
        ),
        (
            "let f = |x: int|: int { let b = [1]; let h = |y: int|: int { b.len() }; h(x) };\n  \
             return f(5);",
            "1",
        ),
        // The same name with another type, outside and inside.
        (
            "let b = 3;\n  let f = |x: int|: int { let b = [1]; b.len() };\n  return f(5) + b.dbl();",
            "7",
        ),
        // Two lambdas with the same name.
        (
            "let f = |x: int|: int { let b = [1]; b.len() };\n  \
             let g = |x: int|: int { let b = 4; b.dbl() };\n  return f(5) + g(5);",
            "9",
        ),
    ] {
        assert_eq!(run(body).as_deref(), Ok(prints), "{body}");
    }
}

/// The other checks see a lambda's variables too, so they find what is wrong.
#[test]
fn mistakes_with_a_lambdas_own_variable() {
    for (lambda, code, at) in [
        (
            "{ let p = P { n: 1, items: [1] }; p.items.nope() }",
            "E141",
            "p.items.nope",
        ),
        ("{ let o = first([1]); if o { return 1; } 0 }", "E116", "o "),
    ] {
        let got = run(&format!("let f = |x: int|: int {lambda};\n  return f(5);"));
        assert_eq!(got, error(code, at), "{lambda}");
    }
}

/// A variable that copies a parameter doesn't get the parameter's type (ruled
/// in #1912), but it does have the type that is written on it.
#[test]
fn a_copy_of_a_parameter_has_the_type_that_is_written_on_it() {
    let function = |copy: &str| {
        run_with(
            &format!("fn q(x: int): int {{\n  {copy}\n  return y.dbl();\n}}"),
            "return q(5);",
        )
    };
    let lambda = |copy: &str| {
        run(&format!(
            "let f = |x: int|: int {{ {copy} y.dbl() }};\n  return f(5);"
        ))
    };

    assert_eq!(function("let y: int = x;").as_deref(), Ok("10"));
    assert_eq!(lambda("let y: int = x;").as_deref(), Ok("10"));
    let unknown = Err(vec![
        ("E065".to_owned(), "y".to_owned()),
        ("E142".to_owned(), "y.dbl".to_owned()),
    ]);
    assert_eq!(function("let y = x;"), unknown);
    assert_eq!(lambda("let y = x;"), unknown);
}

/// Types are kept by name, so two variables of the same name in one function
/// have only one between them. With two written types, neither can be used.
#[test]
fn two_variables_of_one_name_with_different_written_types() {
    let got = run_with(
        "fn q(x: int, s: string): int {\n  \
         if false {\n    let y: string = s;\n    return 0;\n  }\n  \
         let y: int = x;\n  return y.dbl();\n}",
        "return q(5, \"a\");",
    );
    assert_eq!(got, error("E142", "y.dbl"));
}

/// A lambda's parameter without a type takes it from the written type of the
/// variable that the lambda is declared as (#2019, ruled for declarations).
#[test]
fn a_parameter_takes_its_type_from_the_variable() {
    for (declaration, prints) in [
        ("fn(int): int = |x| x", "5"),
        ("fn(int): int = |x| x.dbl()", "10"),
        ("fn(int): int = |x| { let y: int = x; y.dbl() }", "10"),
        ("fn(int): int = |x| 1", "1"),
        ("fn(int): int = |x| { x }", "5"),
        // In a lambda inside it too.
        (
            "fn(int): int = |x| { let h = |y: int|: int { x.dbl() + y }; h(1) }",
            "11",
        ),
        // What is written on the parameter is more specific.
        ("fn(int): float = |x: int| { x + 0.5 }", "5.5"),
    ] {
        let got = run(&format!("let f: {declaration};\n  return INT(f(5));"));
        let whole = prints.split('.').next().unwrap();
        assert_eq!(got.as_deref(), Ok(whole), "{declaration}");
    }
    let array = run("let f: fn(Array<int>): int = |x| x.len();\n  return f([4, 5]);");
    assert_eq!(array.as_deref(), Ok("2"));
    let two = run("let f: fn(int, Array<int>): int = |x, y| x + len(y);\n  return f(5, [1]);");
    assert_eq!(two.as_deref(), Ok("6"));
}

#[test]
fn a_lambda_that_disagrees_with_its_variables_type() {
    // The parameter is a string, whatever the lambda does with it.
    let got = run("let f: fn(string): int = |x| x * 2;\n  return f(\"a\");");
    assert_eq!(got, error("E174", "x"));
    // A type on the parameter wins, so the lambda as a whole doesn't fit.
    let got = run("let f: fn(string): int = |x: int| x * 2;\n  return 1;");
    assert_eq!(got, error("E063", "f"));
    // Nothing is taken over when the number of parameters differs.
    let got = run("let f: fn(int): int = |x, y| x * 2 + y * 2;\n  return 1;");
    assert_eq!(got, error("E063", "f"));
}

/// Only a declaration does this. The rest of #2019 waits for a ruling.
#[test]
fn an_assigned_lambda_needs_its_own_parameter_types() {
    let got = run("let f: fn(int): int = |x| x;\n  f = |z| z;\n  return f(5);");
    assert_eq!(got, error("E065", "z"));
}
