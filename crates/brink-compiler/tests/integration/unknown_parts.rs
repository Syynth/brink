//! A `var` whose type is only known in part, such as `var a = []`. Setting it
//! to a value that fills in the rest used to be an error under strict types:
//! "`a` has type `Array<int>` but its declared type is `Array<Unknown>`".

use super::lambda_locals::{error, run_with};

#[test]
fn an_empty_value_can_be_replaced_by_a_filled_one() {
    for (declaration, value) in [
        ("var a = []", "[1]"),
        ("var a = Map {}", "Map { \"x\": 1 }"),
        ("var a = [[]]", "[[1]]"),
        ("var a = Map { \"x\": [] }", "Map { \"x\": [1] }"),
    ] {
        let got = run_with(declaration, &format!("a = {value};\n  return len(a);"));
        assert_eq!(got.as_deref(), Ok("1"), "{declaration}");
    }
}

#[test]
fn the_part_that_is_known_still_counts() {
    for (declaration, value) in [
        ("var a = []", "4"),
        ("var a = [[]]", "[1]"),
        ("var a: Array<int> = []", "[\"s\"]"),
        ("var a = Map { \"x\": [] }", "Map { \"x\": 1 }"),
    ] {
        let got = run_with(declaration, &format!("a = {value};\n  return 1;"));
        assert_eq!(got, error("E063", "a "), "{declaration}");
    }
}
