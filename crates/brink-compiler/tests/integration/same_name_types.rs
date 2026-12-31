//! Issue #3848: a block, a loop or a lambda can declare a variable with the
//! name of another one, and each has its own type. Strict types used to give
//! both the same one, and refused most of the programs here.

use super::lambda_locals::{error, run_with};

/// Each body as a function's, as a lambda's in a function, and as a top-level
/// lambda's. `x` is the `int` parameter, and each is called with 5.
fn everywhere(body: &str) -> [Result<String, Vec<(String, String)>>; 3] {
    [
        run_with(&format!("fn d(x: int): int {{ {body} }}"), "return d(5);"),
        run_with(
            "",
            &format!("let d = |x: int|: int {{ {body} }};\n  return d(5);"),
        ),
        run_with(
            &format!("var d = |x: int|: int {{ {body} }}"),
            "return d(5);",
        ),
    ]
}

#[test]
fn a_hidden_variable_keeps_its_type() {
    for (body, prints) in [
        // The two examples from the issue.
        ("let y = 1; if x > 2 { let y = \"s\"; } return y;", "1"),
        ("let x = [1]; return len(x);", "1"),
        // Blocks and loops next to each other.
        (
            "if x > 2 { let y = \"s\"; } if x > 3 { let y = 2; return y; } return 0;",
            "2",
        ),
        (
            "for i in [1] { } for i in [\"a\", \"b\"] { return len(i); } return 0;",
            "1",
        ),
        (
            "let n = 0; while n < 3 { let q = [n]; n = n + q.len(); } let q = 4; return q + n;",
            "7",
        ),
        // Every kind of declaration that can hide a parameter.
        ("for x in [\"a\"] { } return x;", "5"),
        ("if first([[1, 2]]) as x { return len(x); } return x;", "2"),
        ("if x > 2 { let x = \"s\"; } return x.dbl();", "10"),
        // The variable's own first value comes from the one it hides.
        (
            "let y = x + 1; if x > 2 { let y = [y]; return y.len(); } return y;",
            "1",
        ),
        ("let y = x * 2; let x = \"s\"; return y;", "10"),
        // Written types.
        (
            "let y: int = 1; if x > 2 { let y: string = \"s\"; y = \"t\"; } y = 2; return y;",
            "2",
        ),
        ("let x: string = \"s\"; return len(x);", "1"),
        // Structs: the inner one has no field `n`.
        (
            "let p = P { n: 1, items: [1] }; if x > 2 { let p = 3; p = 4; } p.n = 2; return p.n;",
            "2",
        ),
        // In a lambda.
        (
            "let y = 1; let g = |z: int|: int { let y = [z + 1]; y.len() }; return y + g(3);",
            "2",
        ),
        (
            "let y = \"s\"; let g = |y: int|: int y + 1; return len(y) + g(3);",
            "5",
        ),
        ("let s = \"s\"; let g = |s| s + 1; return g(1) + x;", "7"),
        (
            "return len(map([1, 2], |x: int| { let x = \"s\"; x })) + x;",
            "7",
        ),
    ] {
        for (place, got) in ["fn", "lambda", "var"].iter().zip(everywhere(body)) {
            assert_eq!(got.as_deref(), Ok(prints), "{place}: {body}");
        }
    }
}

/// What is wrong about one of them is still found, and at the right place.
#[test]
fn mistakes_with_one_of_them() {
    for (body, code, at) in [
        (
            "let y = 1; if x > 2 { let y = \"s\"; y = 2; } return y;",
            "E066",
            "y",
        ),
        (
            "let y: int = 1; if x > 2 { let y = \"s\"; } y = \"t\"; return 1;",
            "E066",
            "y",
        ),
        (
            "if x > 2 { let y: int = 1; } let y: string = 3; return len(y);",
            "E063",
            "y",
        ),
        // Only the outer one is known to be an array.
        (
            "let y = [1]; if x > 2 { let y = []; } return y.len();",
            "E065",
            "y",
        ),
        (
            "let p = P { n: 1, items: [1] }; if x > 2 { let p = 3; p = 4; } return p.m;",
            "E185",
            "m",
        ),
    ] {
        for (place, got) in ["fn", "lambda", "var"].iter().zip(everywhere(body)) {
            assert_eq!(got, error(code, at), "{place}: {body}");
        }
    }
}

/// `q(5)` used to be refused as well, as if `q` wanted an array.
#[test]
fn a_parameters_type_is_its_own() {
    let q = |params: &str, call: &str| {
        run_with(
            &format!("fn q({params}): int {{ let x = [1]; return len(x); }}"),
            &format!("return q({call});"),
        )
    };
    assert_eq!(q("x: int", "5").as_deref(), Ok("1"));
    assert_eq!(q("x: int", "\"a\""), error("E063", "q"));
    // Nothing says what this one is, because no use is of the parameter.
    assert_eq!(q("x", "5"), error("E065", "x"));
    // The wrong argument of a lambda went unnoticed.
    let lambda = "let q = |x: int|: int { let x = \"s\"; 1 };\n  return q(\"a\");";
    assert_eq!(run_with("", lambda), error("E063", "q"));
}

/// In the order of the declarations, not of the names or ids.
#[test]
fn several_mistakes_come_in_order() {
    let zbma = ["z", "b", "m", "a"].map(|name| ("E065".to_owned(), name.to_owned()));
    for got in everywhere("let z; let b; let m; let a; return x + 1;") {
        assert_eq!(got, Err(zbma.to_vec()));
    }
}
