//! Issue #3823: ink's operators and list functions on values of different
//! types. The expected text is inkjs's (`tools/inkjs-oracle`).

// Integration-test convention across this directory: helpers outside
// `#[test]` fns are not covered by clippy.toml's test carve-out.
#![allow(clippy::expect_used)]

use std::sync::Arc;

use brink_runtime::{DotNetRng, RuntimeError, Step, Story};

/// What `{expression}` prints.
fn print(expression: &str) -> Result<String, RuntimeError> {
    let source =
        format!("LIST L = A, B, C\nVAR yes = true\nVAR no = false\n{{{expression}}}\n-> END\n");
    let output = brink_compiler::compile("story.ink", |_| Ok(source.clone()));
    assert!(output.is_ok(), "{:?}\n{source}", output.as_ref().err());
    let data = output.expect("just asserted above").data;
    let (program, line_tables) = brink_runtime::link(&data).expect("link");
    let mut story: Story<DotNetRng> = Story::new(Arc::new(program), line_tables);
    match story.continue_single()? {
        Step::Line(line) => Ok(line.text.trim().to_owned()),
        _ => Ok(String::new()),
    }
}

fn check(cases: &[(&str, &str)]) {
    for (expression, expected) in cases {
        let printed = print(expression);
        assert!(
            printed.as_deref().is_ok_and(|printed| printed == *expected),
            "{expression}: {printed:?}, not {expected:?}"
        );
    }
}

#[test]
fn a_list_in_and_or_counts_as_true_when_it_has_items() {
    check(&[
        ("7 && (A)", "true"),
        ("(A) && 7", "true"),
        ("0 && (A)", "false"),
        ("2.5 && (A,B)", "true"),
        ("true && ()", "false"),
        ("not (A) && (A)", "false"),
        ("(A) && \"a\"", "true"),
        ("(A) && \"\"", "false"),
        ("0 or (A)", "true"),
        ("0 or ()", "false"),
        ("() or true", "true"),
        ("() or \"\"", "false"),
    ]);
}

#[test]
fn a_bool_beside_a_string_is_the_word_true_or_false() {
    check(&[
        ("\"on: \" + true", "on: true"),
        ("false + \"!\"", "false!"),
        ("\"true\" == true", "true"),
        ("true == \"a\"", "false"),
        ("\"\" == false", "false"),
        ("false != \"false\"", "false"),
        ("\"a\" != true", "true"),
    ]);
}

#[test]
fn a_number_or_bool_beside_a_string_in_has_is_text() {
    check(&[
        ("\"route 66\" ? 66", "true"),
        ("\"route 66\" ? 7", "false"),
        ("\"route 66\" !? 7", "true"),
        ("1.5 ? \".\"", "true"),
        ("true has \"ru\"", "true"),
        ("\"it's false\" hasnt false", "false"),
    ]);
}

#[test]
fn a_bool_counts_as_one_or_zero_in_minus_floor_and_ceiling() {
    check(&[
        ("-yes", "-1"),
        ("-no", "0"),
        ("FLOOR(true)", "1"),
        ("CEILING(false)", "0"),
    ]);
}

#[test]
fn the_value_of_a_list_is_its_highest_one() {
    check(&[
        ("LIST_VALUE((A,C,B))", "3"),
        ("LIST_VALUE(B)", "2"),
        ("LIST_VALUE(())", "0"),
    ]);
}

/// The lowest item of a list for the minimum, the highest for the maximum.
#[test]
fn a_range_takes_any_list_as_a_limit() {
    check(&[
        ("LIST_RANGE(LIST_ALL(A), (B,C), 9)", "B, C"),
        ("LIST_RANGE(LIST_ALL(A), 0, (A,B))", "A, B"),
        ("LIST_RANGE(LIST_ALL(A), (B), ())", "B, C"),
        ("LIST_RANGE(LIST_ALL(A), (), (B))", "A, B"),
        ("LIST_RANGE(LIST_ALL(A), \"a\", 2)", "A, B"),
        ("LIST_RANGE(LIST_ALL(A), 2, true)", "B, C"),
    ]);
}

/// ink stops on these too.
#[test]
fn what_ink_refuses_is_still_an_error() {
    for expression in [
        "7 && \"a\"",
        "\"a\" or \"b\"",
        "7 + (A)",
        "(A) == 1",
        "(A) == true",
        "(A) + \"a\"",
        "(A) ? 1",
        "(A) ? \"A\"",
        "1 ? 1",
        "\"a\" - true",
        "\"a\" < true",
        "-\"a\"",
        "FLOOR(\"1\")",
    ] {
        let printed = print(expression);
        assert!(printed.is_err(), "{expression}: {printed:?}");
    }
}
