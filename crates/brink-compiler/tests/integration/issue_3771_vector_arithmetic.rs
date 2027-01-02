//! Issue #3771: strict typing accepts the ruled vector operators whose two
//! sides have different types (`docs/tower-mini-spec.md` T3 and F31).

#![allow(clippy::unwrap_used, clippy::expect_used)]

use brink_compiler::{CompileError, CompileOutput, Dialect, OptionOverrides};

const SETUP: &str = "~ temp v2 = vec2(1.0, 2.0)
~ temp v3 = vec3(1.0, 2.0, 3.0)
~ temp v4 = vec4(1.0, 2.0, 3.0, 4.0)
~ temp q = quat(0.0, 0.0, 0.0, 1.0)
~ temp m2 = mat2(vec2(1.0, 0.0), vec2(0.0, 1.0))
~ temp m3 = mat3(vec3(1.0, 0.0, 0.0), vec3(0.0, 1.0, 0.0), vec3(0.0, 0.0, 1.0))
~ temp i = 2
~ temp f = 2.0
";

fn compile(body: &str) -> Result<CompileOutput, CompileError> {
    let source = format!("-> k\n=== k ===\n{SETUP}{body}\n-> END\n");
    let options = OptionOverrides {
        dialect: Some(Dialect::Brink),
        ..OptionOverrides::default()
    };
    brink_compiler::compile_with_options("main.ink", |_| Ok(source.clone()), options)
}

fn play(output: &CompileOutput) -> Result<String, brink_runtime::RuntimeError> {
    let (program, tables) = brink_runtime::link(&output.data).expect("link");
    let mut story =
        brink_runtime::Story::<brink_runtime::DotNetRng>::new(std::sync::Arc::new(program), tables);
    let mut text = String::new();
    for _ in 0..16 {
        match story.continue_single()? {
            brink_runtime::Step::Line(line) => text.push_str(&line.text),
            _ => break,
        }
    }
    Ok(text)
}

/// The declared type of `r` is the type of the result, so a wrong result
/// type is E063.
#[test]
fn mixed_operators_have_the_ruled_result_type() {
    for (ty, expr) in [
        ("vec2", "v2 * f"),
        ("vec2", "v2 * i"),
        ("vec2", "f * v2"),
        ("vec2", "i * v2"),
        ("vec2", "v2 / f"),
        ("vec2", "v2 / i"),
        ("vec3", "v3 * f"),
        ("vec3", "i * v3"),
        ("vec3", "v3 / 2"),
        ("vec4", "v4 * 2.0"),
        ("vec4", "v4 / 2"),
        ("mat2", "m2 * f"),
        ("mat3", "m3 * 2"),
        ("vec2", "m2 * v2"),
        ("vec3", "m3 * v3"),
        ("vec3", "q * v3"),
        ("vec3", "q * v3 * f + v3"),
    ] {
        let body = format!("~ temp r: {ty} = {expr}\n{{r == {expr}}}");
        let output = compile(&body);
        assert!(output.is_ok(), "{expr}: {:?}", output.err());
        let output = output.expect("just asserted above");
        assert_eq!(play(&output).expect(expr).trim(), "true", "{expr}");
        let wrong = format!("~ temp r: string = {expr}\n{{r}}");
        assert!(compile(&wrong).is_err(), "{expr} is not a string");
    }
}

/// What the runtime refuses is still an error when compiling.
#[test]
fn operators_that_are_not_ruled_are_still_errors() {
    for expr in [
        "v2 + f", "v2 - i", "f / v2", "f * m2", "m2 / f", "q * f", "v3 * q", "v3 * m3", "m2 * v3",
        "v2 * v3", "v2 == f",
    ] {
        assert!(compile(&format!("{{{expr}}}")).is_err(), "{expr}");
    }
}
