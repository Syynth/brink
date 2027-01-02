//! Issues #3967 and #3968 in `.brink`: a line break at the end of a printed
//! string ends the line, and a line that printed only `""` is a blank line.
//! The `.ink` stories are in `tests/tier4-generated/`, compared with ink.

// Integration-test convention across this directory: helpers outside
// `#[test]` fns are not covered by clippy.toml's test carve-out.
#![allow(clippy::expect_used)]

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use brink_runtime::transcript::{read_transcript, render_transcript, write_transcript};
use brink_runtime::{DotNetRng, Step, Story};

/// Compile one file. A `.brink` entry is found by walking a real directory,
/// so it goes through one.
fn load(file: &str, source: &str) -> Story<DotNetRng> {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let dir = std::env::temp_dir().join(format!(
        "brink-issue-3967-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&dir).expect("create the fixture directory");
    std::fs::write(dir.join(file), source).expect("write the fixture");
    let output = brink_compiler::compile_path(&dir.join(file));
    std::fs::remove_dir_all(&dir).expect("remove the fixture directory");
    assert!(output.is_ok(), "{:?}\n{source}", output.as_ref().err());
    let output = output.expect("just asserted above");
    let (program, line_tables) = brink_runtime::link(&output.data).expect("link");
    Story::<DotNetRng>::new(Arc::new(program), line_tables)
}

fn lines(story: &mut Story<DotNetRng>) -> Vec<String> {
    let mut lines = Vec::new();
    for _ in 0..50 {
        match story.continue_single().expect("runtime") {
            Step::Line(line) => lines.push(line.text),
            _ => break,
        }
    }
    lines
}

/// The lines of a `.brink` flow with `line` between an `x` and a `y`.
fn play(line: &str) -> Vec<String> {
    let source = format!(
        r#"var s = "a\n"
var e = ""
var no = false

fn empty() {{
  return "";
}}

fn nothing() {{
  return;
}}

flow main() {{
  x
  {line}
  y
  -> END
}}
"#
    );
    lines(&mut load("story.brink", &source))
}

#[test]
fn a_line_break_at_the_end_of_a_string_ends_the_line() {
    assert_eq!(play("{s}"), ["x\n", "a\n", "y\n"]);
    assert_eq!(play("k {s}"), ["x\n", "k a\n", "y\n"]);
    assert_eq!(play("{s} c"), ["x\n", "a\n", "c\n", "y\n"]);
    assert_eq!(play("{s}{s}"), ["x\n", "a\n", "a\n", "y\n"]);
}

#[test]
fn a_call_that_returns_an_empty_string_makes_a_blank_line() {
    for blank in ["{empty()}", "{empty()}{if no: a}", "{nothing()}{e}"] {
        assert_eq!(play(blank), ["x\n", "\n", "y\n"], "{blank}");
    }
    for dropped in ["{nothing()}", "{nothing()}{if no: a}"] {
        assert_eq!(play(dropped), ["x\n", "y\n"], "{dropped}");
    }
}

/// As in ink, a `#` with nothing after it is a tag on a choice and not on a line
/// (#3977).
#[test]
fn an_empty_tag_is_only_on_a_choice() {
    let story = |body: &str| {
        load(
            "story.brink",
            &format!("flow main() {{\n{body}  -> END\n}}\n"),
        )
    };
    let mut lines = story("  a #\n  b # # c\n  #\n  d\n");
    for (text, tags) in [("a\n", vec![]), ("b\n", vec!["c"]), ("d\n", vec![])] {
        let step = lines.continue_single().expect("runtime");
        assert!(
            matches!(&step, Step::Line(line) if line.text == text && line.tags == tags),
            "{text:?} {tags:?}: {step:?}"
        );
    }
    let step = story("  {?\n  * a #\n  }\n")
        .continue_single()
        .expect("runtime");
    assert!(
        matches!(&step, Step::Choices(choices) if choices[0].tags == [""]),
        "{step:?}"
    );
}

/// The pieces of the line are in the saved transcript like any others.
#[test]
fn a_saved_transcript_keeps_the_lines() {
    let source = "VAR x = true\n~ temp s = \"a{x:\n  q\n}\"\no {s} c\n{s}{s}\n-> END\n";
    let mut story = load("story.ink", source);
    let played = lines(&mut story);
    assert_eq!(played, ["o a\nq\n", "c\n", "a\nq\n", "a\nq\n"]);

    let program = story.program();
    let expected = story.resolve_transcript_slice(0..story.transcript_len());
    let saved = write_transcript(
        story.transcript(),
        program.source_checksum(),
        story.fragments(),
    );
    let read = read_transcript(&saved).expect("reads back");
    let tables = story.line_tables();
    let again = render_transcript(&read.parts, program, tables, None, &read.fragments);
    assert_eq!(again, expected);
}
