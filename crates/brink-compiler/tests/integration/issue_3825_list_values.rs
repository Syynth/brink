//! Issue #3825: a list item's value can be negative, and can come after the
//! `)` of an item that starts in the list. The expected text is inkjs's
//! (`tools/inkjs-oracle`).

// Integration-test convention across this directory: helpers outside
// `#[test]` fns are not covered by clippy.toml's test carve-out.
#![allow(clippy::expect_used)]

use std::sync::Arc;

use brink_runtime::{DotNetRng, Step, Story};

/// The items' values, the items with the values -2 to 0, and what the list
/// starts with.
fn play(items: &str) -> String {
    let source = format!(
        "LIST L = {items}\n\
         {{LIST_VALUE(A)}} {{LIST_VALUE(B)}} {{LIST_VALUE(C)}}: \
         {{L(-2)}} {{L(-1)}} {{L(0)}}: {{L}}\n-> END\n"
    );
    let output = brink_compiler::compile("story.ink", |_| Ok(source.clone()));
    assert!(output.is_ok(), "{:?}\n{source}", output.as_ref().err());
    let data = output.expect("just asserted above").data;
    let (program, line_tables) = brink_runtime::link(&data).expect("link");
    let mut story: Story<DotNetRng> = Story::new(Arc::new(program), line_tables);
    let mut text = String::new();
    for _ in 0..100 {
        match story.continue_single().expect("runtime") {
            Step::Line(line) => text += &line.text,
            _ => break,
        }
    }
    text
}

#[test]
fn a_value_can_be_negative() {
    for (items, expected) in [
        ("A = -2, B, C", "-2 -1 0: A B C:\n"),
        ("A= - 2, B, C", "-2 -1 0: A B C:\n"),
        ("A = 5, B = -3, C", "5 -3 -2: C :\n"),
        ("(A = -2), B, (C)", "-2 -1 0: A B C: A, C\n"),
        ("A = -0, B, C", "0 1 2: A:\n"),
    ] {
        assert_eq!(play(items), expected, "{items}");
    }
}

#[test]
fn a_value_can_come_after_the_bracket() {
    for (items, expected) in [
        ("(A) = 2, B, C", "2 3 4: : A\n"),
        ("(A) = -2, B, (C)", "-2 -1 0: A B C: A, C\n"),
        ("(A), B, (C)=0", "1 2 0: C: C, A\n"),
    ] {
        assert_eq!(play(items), expected, "{items}");
    }
}

#[test]
fn what_is_no_whole_number_is_refused() {
    for items in ["A = --2", "A = +2", "A = 1.5", "A = -", "(A = 1) = 2"] {
        let source = format!("LIST L = {items}\nHi.\n-> END\n");
        let output = brink_compiler::compile("story.ink", |_| Ok(source.clone()));
        assert!(output.is_err(), "{items}");
    }
}
