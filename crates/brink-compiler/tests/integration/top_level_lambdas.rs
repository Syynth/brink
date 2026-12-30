//! Lambdas that a top-level `var` or `const` is declared as (issue #3846).
//! brink used to work out no types for them, so they could do less than the
//! same lambda in a function, and mistakes in them went unnoticed.

use super::lambda_locals::{error, run_with};

/// `d` has the type that is written on its lambda.
#[test]
fn a_variable_has_its_lambdas_type() {
    for (declarations, body, prints) in [
        ("var d = |x: int|: int x + 1", "return d(5);", "6"),
        ("const d = |x: int|: int x + 1", "return d(5);", "6"),
        // Without all of its types it can still be called.
        ("var d = |x: int| x + 1", "return d(5);", "6"),
        ("var d = |x|: int x + 1", "return d(5);", "6"),
        ("var d = |x| x + 1", "return d(5);", "6"),
        ("var d = ||: int 4", "return d();", "4"),
        // It can be passed on, and changed.
        (
            "var d = |x: int|: int x + 1\nfn ap(f: fn(int): int): int {\n  return f(3);\n}",
            "return ap(d);",
            "4",
        ),
        (
            "var d = |x: int|: int x + 1",
            "d = |x: int|: int x + 2;\n  return d(5);",
            "7",
        ),
        (
            "var d = |x| x + 1",
            "d = |x: int|: int x + 2;\n  return d(5);",
            "7",
        ),
    ] {
        let got = run_with(declarations, body);
        assert_eq!(got.as_deref(), Ok(prints), "{declarations}: {body}");
    }
}

#[test]
fn mistakes_with_a_variables_lambda() {
    let d = "var d = |x: int|: int x + 1";
    for (declarations, body, at) in [
        (d, "return d(\"a\");", "d"),
        (d, "return d(1, 2);", "d"),
        (d, "d = |x: string|: int 2;\n  return d(5);", "d "),
        (
            "var d = |x: string|: int 1\nfn ap(f: fn(int): int): int {\n  return f(3);\n}",
            "return ap(d);",
            "ap",
        ),
    ] {
        let got = run_with(declarations, body);
        assert_eq!(got, error("E063", at), "{declarations}: {body}");
    }
}
