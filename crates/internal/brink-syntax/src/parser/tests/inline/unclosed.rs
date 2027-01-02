//! A `{` without its `}` (#3942).

use crate::SyntaxKind::{IDENTIFIER, KNOT_HEADER, STITCH_HEADER};
use crate::parse;

/// The knots and stitches of `source`, which has to come back unchanged.
fn names(source: &str) -> Vec<String> {
    let root = parse(source).syntax();
    assert_eq!(root.text().to_string(), source);
    root.descendants()
        .filter(|node| matches!(node.kind(), KNOT_HEADER | STITCH_HEADER))
        .filter_map(|header| header.children().find(|node| node.kind() == IDENTIFIER))
        .map(|name| name.text().to_string())
        .collect()
}

/// ink refuses a header in a `{…}`, so there is only one way to read these.
#[test]
fn a_header_ends_the_blocks_above_it() {
    for block in [
        "{x:\nYou look around.",
        "{x: yes",
        "{x: {y: yes\nno",
        "{\n- x:\nyes",
        "{\n- x: yes\n- else:\n{y:\n- 1: one",
        "{stopping:\n- first",
        "{&first|",
        "{x",
        "{",
        "{x:\n* a choice",
        "{x:\n* [a choice",
        "{x:\n~ foo(",
        "{x:\n~ y = \"abc",
        "{x:\n~ y = #{ a: 1,",
        "{x:\nsome \"text {y:",
        "* a choice {x:\nyes",
        "- a gather {x:\nyes",
        "A line {x:\nyes",
        "A line # tag {x:\nyes",
        "~ y = \"{x:\nyes",
    ] {
        let source = format!("== a ==\n{block}\n== b ==\nHi.\n= c\n-> b\n");
        assert_eq!(names(&source), ["a", "b", "c"], "{source}");

        let source = format!("{block}\n  = a\nHi.\n  /* x */ == b\n{block}\n= c\n-> b\n");
        assert_eq!(names(&source), ["a", "b", "c"], "{source}");
    }
}

#[test]
fn a_declaration_ends_there_too() {
    let source = "STRUCT Point = #{\n  x: int,\n== a ==\nHi.\n";
    assert_eq!(names(source), ["a"]);
}

/// These only look like headers, or aren't at the start of a line.
#[test]
fn what_is_no_header_ends_nothing() {
    for line in ["x == 2", "=> a", "= = a", "\\== a", "/* \n== a */"] {
        let source = format!("{{x:\n{line}\n}}\n== b ==\nHi.\n");
        assert_eq!(names(&source), ["b"], "{source}");
    }
}

/// The errors of `source`, each with the text it points at.
fn errors(source: &str) -> Vec<(String, &str, usize)> {
    parse(source)
        .errors()
        .iter()
        .map(|error| {
            let range = std::ops::Range::<usize>::from(error.range);
            let start = range.start;
            (error.message.clone(), &source[range], start)
        })
        .collect()
}

const NEVER_CLOSED: &str = "this `{` is never closed";

/// Without the error these would play, and ink refuses them.
#[test]
fn a_block_left_open_is_an_error_where_it_starts() {
    for (source, start) in [
        ("{x:\nyes\n", 0),
        ("{x: yes", 0),
        ("Hi {x", 3),
        ("{\n- x:\nyes\n", 0),
        ("{stopping:\n- yes\n", 0),
        ("* a {x: b", 4),
        ("{x:\nyes\n== a ==\nHi.\n", 0),
        ("{\n- x:\nyes\n= a\nHi.\n", 0),
    ] {
        assert_eq!(
            errors(source),
            [(NEVER_CLOSED.into(), "{", start)],
            "{source}"
        );
    }
}

#[test]
fn a_block_in_a_line_has_to_end_there() {
    let message = "this `{` has no `}` on its line".to_owned();
    assert_eq!(errors("Hi {x\nyes\n"), [(message, "{", 3)]);
}

#[test]
fn each_open_block_has_its_error() {
    let source = "{x:\n{\n- y: {z: yes\n";
    let mut starts: Vec<_> = errors(source)
        .into_iter()
        .map(|(_, _, start)| start)
        .collect();
    starts.sort_unstable();
    assert_eq!(starts, [0, 4, 11]);
}
