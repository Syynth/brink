//! Issue #3773: strict typing knows what ink's own functions return, as it
//! does for brink's.

#![allow(clippy::expect_used)]

use brink_compiler::{CompileError, CompileOutput, Dialect, OptionOverrides, TypePolicy};
use brink_format::Value;

fn compile(body: &str, types: TypePolicy) -> Result<CompileOutput, CompileError> {
    let source = format!(
        "LIST L = a, (b), c\nVAR x = 0\n-> k\n=== k ===\n~ temp i = 3\n~ temp f = 2.5\n{body}\n-> END\n"
    );
    let options = OptionOverrides {
        dialect: Some(Dialect::Brink),
        types: Some(types),
        ..OptionOverrides::default()
    };
    brink_compiler::compile_with_options("main.ink", |_| Ok(source.clone()), options)
}

/// The type of value the expression gives when played.
fn played_type(expr: &str) -> &'static str {
    let output = compile(&format!("~ x = {expr}"), TypePolicy::Gradual).expect("compiles");
    let (program, tables) = brink_runtime::link(&output.data).expect("links");
    let mut story =
        brink_runtime::Story::<brink_runtime::DotNetRng>::new(std::sync::Arc::new(program), tables);
    story.continue_maximally().expect("plays");
    match story.variable("x") {
        Some(Value::Int(_)) => "int",
        Some(Value::Float(_)) => "float",
        Some(Value::List(_)) => "L",
        _ => "something else",
    }
}

#[test]
fn each_function_has_the_type_it_returns() {
    for (expr, ty) in [
        ("RANDOM(1, 6)", "int"),
        ("TURNS()", "int"),
        ("TURNS_SINCE(-> k)", "int"),
        ("READ_COUNT(-> k)", "int"),
        ("CHOICE_COUNT()", "int"),
        ("INT(f)", "int"),
        ("FLOAT(i)", "float"),
        ("FLOOR(f)", "float"),
        ("FLOOR(i)", "int"),
        ("CEILING(f)", "float"),
        ("CEILING(i)", "int"),
        ("POW(f, 2)", "float"),
        ("POW(i, 2)", "float"),
        ("MIN(i, 4)", "int"),
        ("MAX(i, f)", "float"),
        ("MAX(f, i)", "float"),
        ("MAX(f, 1.0)", "float"),
        ("LIST_COUNT(L)", "int"),
        ("LIST_VALUE(L)", "int"),
        ("LIST_MIN(L)", "L"),
        ("LIST_MAX(L)", "L"),
        ("LIST_ALL(L)", "L"),
        ("LIST_INVERT(L)", "L"),
        ("LIST_RANGE(L, 1, 2)", "L"),
        ("LIST_RANDOM(L)", "L"),
        ("L(1)", "L"),
        ("L()", "L"),
    ] {
        assert_eq!(played_type(expr), ty, "{expr}");
        let written = if ty == "L" { "List<L>" } else { ty };
        for (annotation, accepted) in [("", true), (written, true), ("string", false)] {
            let colon = if annotation.is_empty() { "" } else { ": " };
            let body = format!("~ temp r{colon}{annotation} = {expr}\n{{r}}");
            let output = compile(&body, TypePolicy::Strict);
            assert_eq!(output.is_ok(), accepted, "{body}: {:?}", output.err());
        }
    }
}
