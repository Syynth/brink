//! #3778: ink's `(-> x)` parameter is a divert target under strict typing,
//! with no annotation needed.

use std::collections::HashMap;

use brink_compiler::{CompileError, DiagnosticCode, Dialect, OptionOverrides, Severity};

/// The errors `source` gets under strict typing.
fn errors(source: &str) -> Vec<(DiagnosticCode, String)> {
    let source = format!("{source}=== foo ===\nFoo.\n-> END\n");
    let files: HashMap<&str, &str> = HashMap::from([("main.ink", source.as_str())]);
    let options = OptionOverrides {
        dialect: Some(Dialect::Brink),
        ..OptionOverrides::default()
    };
    let result = brink_compiler::compile_with_options(
        "main.ink",
        |path| {
            files
                .get(path)
                .map(|s| (*s).to_owned())
                .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, path.to_owned()))
        },
        options,
    );
    match result {
        Ok(_) => Vec::new(),
        Err(CompileError::Diagnostics(diagnostics)) => diagnostics
            .into_iter()
            .filter(|d| d.severity == Severity::Error)
            .map(|d| (d.code, d.message))
            .collect(),
        Err(other) => vec![(DiagnosticCode::E001, format!("{other:?}"))],
    }
}

#[test]
fn a_divert_parameter_needs_no_annotation() {
    for story in [
        "-> k(-> foo)\n=== k(-> x) ===\n-> x\n",
        "-> k(-> foo) ->\n-> END\n=== k(-> x) ===\nHi.\n->-> x\n",
        "-> k(-> foo)\n=== k(-> x) ===\nHi.\n-> END\n",
        "-> k.s(-> foo)\n=== k ===\n= s(-> x)\n-> x\n",
        "{f(-> foo)}\n=== function f(-> x) ===\n~ return TURNS_SINCE(x) == 0\n",
        "-> k(-> foo)\n=== k(-> x: divert) ===\n-> x\n",
    ] {
        assert_eq!(errors(story), [], "{story}");
    }
}

#[test]
fn a_function_checks_what_its_divert_parameter_is_given() {
    let found = errors("{f(1)}\n=== function f(-> x) ===\n~ return TURNS_SINCE(x) == 0\n");
    assert!(
        matches!(found.as_slice(), [(DiagnosticCode::E063, _)]),
        "{found:?}"
    );
}
