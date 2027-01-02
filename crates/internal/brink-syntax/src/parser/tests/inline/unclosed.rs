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
