use crate::lir_lowering::support::*;
use brink_ir::{DiagnosticCode, Severity};

/// The codes `source` gets, with the text each one points at.
fn found(source: &str) -> Vec<(DiagnosticCode, &str)> {
    let (_program, diagnostics) = lower_ink_with_warnings(source);
    diagnostics
        .iter()
        .map(|d| (d.code, &source[d.range]))
        .collect()
}

/// ink: "Constant strings cannot contain any logic." The `{…}` used to be
/// dropped, so `greeting` was `"hello "` (issue #3216).
#[test]
fn a_string_default_cannot_contain_logic() {
    assert_eq!(DiagnosticCode::E030.severity(), Severity::Error);
    for decl in ["VAR", "CONST"] {
        let source = format!("VAR name = \"world\"\n{decl} greeting = \"hello {{name}}\"\n");
        assert_eq!(found(&source), [(DiagnosticCode::E030, "name")], "{source}");
    }
    // A literal has no range of its own, so the declaration stands in.
    assert_eq!(
        found("VAR x = \"n: {3}\"\n"),
        [(DiagnosticCode::E030, "VAR x = \"n: {3}\"\n")]
    );
}

/// These used to be stored as nothing at all, without a diagnostic.
#[test]
fn an_operation_with_no_compile_time_result_is_an_error() {
    for value in [
        "\"a\" + 1",
        "(p) + (q)",
        "(p, q) ? p",
        "1 / 0",
        "1 % 0",
        "-\"a\"",
        "L",
    ] {
        let source = format!("LIST L = p, q\nVAR x = {value}\n");
        let codes: Vec<_> = found(&source).into_iter().map(|(code, _)| code).collect();
        assert_eq!(codes, [DiagnosticCode::E083], "{source}");
    }
}

#[test]
fn a_constant_operation_still_folds() {
    for value in [
        "2 * 3",
        "\"a\" + \"b\"",
        "-c",
        "c + 1.5",
        "not true",
        "true and false",
        "p",
        "(p, q)",
        "()",
        "-> k",
    ] {
        let source = format!("LIST L = p, q\nCONST c = 2\nVAR x = {value}\n=== k ===\n-> END\n");
        assert_eq!(found(&source), [], "{source}");
    }
}
