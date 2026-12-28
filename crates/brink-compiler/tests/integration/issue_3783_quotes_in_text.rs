//! Issue #3783: a `"` in text is an ordinary character, so what follows it
//! still counts: diverts, tags, comments, escapes, glue and separators.
//!
//! Expected outputs are inkjs 2.4.0's, via `tools/inkjs-oracle`.

#![allow(clippy::expect_used)]

use std::sync::Arc;

use brink_runtime::{DotNetRng, Step, Story};

/// Play one file, always taking the first choice. Each line is followed by
/// its tags.
fn play(source: &str) -> String {
    let output = brink_compiler::compile("story.ink", |_| Ok(source.to_owned()));
    assert!(output.is_ok(), "{:?}\n{source}", output.as_ref().err());
    let data = output.expect("just asserted above").data;
    let (program, line_tables) = brink_runtime::link(&data).expect("links");
    let mut story = Story::<DotNetRng>::new(Arc::new(program), line_tables);
    let mut text = String::new();
    for _ in 0..50 {
        match story.continue_single().expect("plays") {
            Step::Line(line) => {
                text.push_str(line.text.trim_end());
                for tag in &line.tags {
                    text.push_str(" #");
                    text.push_str(tag);
                }
                text.push('\n');
            }
            Step::Choices(_) => story.choose(0).expect("takes the choice"),
            Step::Done | Step::End | Step::Suspended => return text,
        }
    }
    text
}

#[track_caller]
fn assert_plays(body: &str, expected: &str) {
    let story = format!("{body}\n-> END\n=== k ===\nK\n-> END\n=== function f(x)\n~ return x\n");
    assert_eq!(play(&story), expected, "{body}");
}

#[test]
fn a_line_with_an_open_quote() {
    assert_plays("\"Go on. -> k", "\"Go on. K\n");
    assert_plays("\"Item #4", "\"Item #4\n");
    assert_plays("\"Hello. // note", "\"Hello.\n");
    assert_plays("\"one <>\ntwo", "\"one two\n");
}

#[test]
fn a_line_with_closed_quotes() {
    assert_plays("\"Item #4\"", "\"Item #4\"\n");
    assert_plays("\"Item \\#4,\" I said.", "\"Item #4,\" I said.\n");
    assert_plays("\"Hello /* aside */ there.\"", "\"Hello there.\"\n");
    assert_plays(r#""a \{b\} c""#, "\"a {b} c\"\n");
    assert_plays(r#""a" "b" "c -> k"#, "\"a\" \"b\" \"c K\n");
}

#[test]
fn quotes_around_and_in_logic() {
    assert_plays("\"She said {true:\"yes|no}", "\"She said \"yes\n");
    assert_plays("{true: \"a|b\"}", "\"a\n");
    assert_plays("{She said \"hi|bye\"}", "She said \"hi\n");
    assert_plays(
        "say \"{f(\"a\")}\" and \"{f(\"b\")} -> k",
        "say \"a\" and \"b K\n",
    );
    assert_plays(
        "x \"a {true:\"b {true:\"c|d} e|f} -> k",
        "x \"a \"b \"c e K\n",
    );
    assert_plays("{true:\n  \"one -> k\n- else: \"two\n}", "\"one K\n");
}

#[test]
fn quotes_in_choices() {
    assert_plays(
        "* \"Go[ on. #t\"],\" I said. \"Now\n  \"then -> k",
        "\"Go,\" I said. \"Now\n\"then K\n",
    );
    assert_plays(
        "* \"tired[.\"] she said \"x -> k",
        "\"tired she said \"x K\n",
    );
}

#[test]
fn string_values_are_unchanged() {
    assert_plays(
        "~ temp s = \"a [b] <> c -> d # e // f\"\n{s}",
        "a [b] <> c -> d # e // f\n",
    );
    assert_plays("{\"a|b\"}", "a|b\n");
}

/// As in ink, the divert ends the line, so the closing quote is an error.
#[test]
fn a_divert_in_closed_quotes_is_an_error() {
    let source = "\"Go -> k\"\n=== k ===\nK\n-> END\n";
    assert!(brink_compiler::compile("story.ink", |_| Ok(source.to_owned())).is_err());
}
