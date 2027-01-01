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
        (d, "d = |x: string|: int 2;\n  return d(5);", "d"),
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

/// `var d` with this lambda, called with 5, with and without a written type.
fn call(lambda: &str) -> [Result<String, Vec<(String, String)>>; 2] {
    ["", ": fn(int): int"].map(|ty| {
        run_with(
            &format!("var g = 7\nvar d{ty} = |x: int|: int {lambda}"),
            "return d(5);",
        )
    })
}

#[test]
fn a_lambda_can_do_what_it_can_in_a_function() {
    for (lambda, prints) in [
        ("{ let b = [1]; b.len() }", "1"),
        ("{ let p = P { n: 1, items: [1, 2] }; p.items.len() }", "2"),
        ("{ let y = dbl(x); y.dbl() }", "20"),
        ("{ let y: int = x; y.dbl() }", "10"),
        ("{ g.dbl() + x }", "19"),
        (
            "{ let h = |y: int|: int { let b = [1]; b.len() }; h(x) }",
            "1",
        ),
        ("{ let o = first([x]); o or 3 }", "5"),
        // It calls itself.
        ("{ if x > 7 { return x; } d(x + 1) }", "8"),
    ] {
        for got in call(lambda) {
            assert_eq!(got.as_deref(), Ok(prints), "{lambda}");
        }
    }
}

/// These compiled, and then printed the wrong thing or stopped the story.
#[test]
fn mistakes_in_a_top_level_lambda() {
    for (lambda, code, at) in [
        ("{ dbl(\"a\") }", "E063", "dbl"),
        ("{ let b: int = \"a\"; 1 }", "E063", "b "),
        ("{ g = \"a\"; 1 }", "E063", "g"),
        ("{ \"a\" }", "E174", "int"),
        ("{ let o = first([1]); if o { return 1; } 0 }", "E116", "o"),
        ("{ let p = P { n: 1, items: [] }; p.zz }", "E185", "zz"),
        ("{ let b = []; 1 }", "E065", "b"),
        ("{ let h = |y| y; 1 }", "E065", "y"),
    ] {
        for got in call(lambda) {
            let (code_found, at_found) = got.unwrap_err()[0].clone();
            assert_eq!(code_found, code, "{lambda}");
            assert_eq!(at_found.trim_end(), at.trim_end(), "{lambda}");
        }
    }
}

#[test]
fn a_parameter_takes_its_type_from_the_variable() {
    let top = |declaration: &str, body: &str| run_with(declaration, body);
    for declared in ["var", "const"] {
        let array = format!("{declared} d: fn(Array<int>): int = |x| x.len()");
        assert_eq!(top(&array, "return d([4, 5]);").as_deref(), Ok("2"));
        let wrong = format!("{declared} d: fn(string): int = |x| x * 2");
        assert_eq!(top(&wrong, "return 1;"), error("E063", "x * 2"));
        let wrong = format!("{declared} d: fn(string): int = |x: int| x * 2");
        assert_eq!(top(&wrong, "return 1;"), error("E063", "d"));
        let wrong = format!("{declared} d: fn(int): int = |x, y| x * 2 + y * 2");
        assert_eq!(top(&wrong, "return 1;"), error("E063", "d"));
    }
}

#[test]
fn top_level_lambdas_can_use_each_other() {
    for declarations in [
        "var e = |x: int|: int x + 1\nvar d = |x: int|: int { e(x) + e(x) }",
        "var d = |x: int|: int { e(x) + e(x) }\nvar e = |x: int|: int x + 1",
        // The same names in both.
        "var e = |b: int|: int { let c = [1]; c.len() + 5 }\n\
         var d = |x: int|: int { let b = \"s\"; let c = 2; e(c) + e(x) }",
    ] {
        let got = run_with(declarations, "return d(5);");
        assert_eq!(got.as_deref(), Ok("12"), "{declarations}");
    }
}
