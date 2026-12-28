//! Issue #3766: a blank value that comes first in a turn, or first in a built
//! string, is still output.
//!
//! In ink an empty or blank string counts as content, so the newline after it
//! is kept, and its spaces stay in a string being built. brink used to drop
//! it, which lost the blank line and glued words together. Expected outputs
//! are inkjs 2.4.0's, via `tools/inkjs-oracle`.

#![allow(clippy::expect_used)]

use std::sync::Arc;

use brink_runtime::{DotNetRng, Step, Story};

/// Play one file, always taking the first choice, and join what it prints.
fn play(source: &str) -> String {
    let output = brink_compiler::compile("story.ink", |_| Ok(source.to_owned()));
    assert!(output.is_ok(), "{:?}\n{source}", output.as_ref().err());
    let data = output.expect("just asserted above").data;
    let (program, line_tables) = brink_runtime::link(&data).expect("links");
    let mut story = Story::<DotNetRng>::new(Arc::new(program), line_tables);
    let mut text = String::new();
    for _ in 0..50 {
        match story.continue_single().expect("plays") {
            Step::Line(line) => text.push_str(&line.text),
            Step::Choices(_) => story.choose(0).expect("takes the choice"),
            Step::Done | Step::End | Step::Suspended => return text,
        }
    }
    text
}

const PRELUDE: &str = "VAR e = \"\"\nVAR sp = \" \"\nVAR no = false\nVAR n = 3\n";

#[track_caller]
fn assert_plays(body: &str, expected: &str) {
    assert_eq!(play(&format!("{PRELUDE}{body}")), expected, "{body}");
}

#[test]
fn a_blank_first_line_is_printed() {
    for line in ["{e}", "{sp}", "{\"\"}", "{e}{e}", "{e}{no:x}", "{no:x}{e}"] {
        assert_plays(&format!("{line}\n-> END\n"), "\n");
        assert_plays(&format!("{line}\ny\n-> END\n"), "\ny\n");
        assert_plays(&format!("* [a]\n  {line}\n  y\n  -> END\n"), "\ny\n");
    }
    assert_plays("{e}\n{e}\ny\n-> END\n", "\n\ny\n");
    assert_plays("* [a]{e}\n  y\n  -> END\n", "\ny\n");
    assert_plays("{e} # tag\ny\n-> END\n", "\ny\n");
}

/// Only the space between the two conditionals is left of the line.
#[test]
fn a_first_line_of_only_a_space_is_printed() {
    assert_plays("{no:x} {no:z}\n-> END\n", "\n");
}

#[test]
fn a_tunnel_that_prints_only_a_blank_value_prints_a_line() {
    assert_plays(
        "* [a]\n  -> t ->\n  -> END\n=== t ===\n{e}{no:x}\n->->\n",
        "\n",
    );
}

#[test]
fn a_built_string_keeps_its_leading_space() {
    assert_plays(
        "~ temp t = \" {n} left\"\nYou have{t}.\n-> END\n",
        "You have 3 left.\n",
    );
    assert_plays("~ temp t = \"{sp}x\"\n[{t}]\n-> END\n", "[ x]\n");
    assert_plays("~ temp t = \" {no:x}y\"\n[{t}]\n-> END\n", "[ y]\n");
}

/// What must not gain a line: a conditional that prints nothing, glue, and a
/// function that prints only a blank value.
#[test]
fn nothing_else_gains_a_line() {
    assert_plays("{no:x}\ny\n-> END\n", "y\n");
    assert_plays("{no:x}{no:z}\ny\n-> END\n", "y\n");
    assert_plays("{e}<>\ny\n-> END\n", "y\n");
    assert_plays("{e}x\n-> END\n", "x\n");
    assert_plays("{sp}x\n-> END\n", "x\n");
    assert_plays("~ f()\ny\n-> END\n=== function f() ===\n{e}\n", "y\n");
}
