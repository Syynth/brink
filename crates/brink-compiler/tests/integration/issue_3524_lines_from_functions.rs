//! Issue #3524: a function that prints several lines, called inside a line
//! of text, gave the host one line with breaks in it. ink ends a line at
//! each break. The function's tags were lost as well (#3791). The expected
//! lines are inkjs's (`tools/inkjs-oracle`).

// Integration-test convention across this directory: helpers outside
// `#[test]` fns are not covered by clippy.toml's test carve-out.
#![allow(clippy::expect_used)]

use std::sync::Arc;

use brink_format::{LineContent, LinePart};
use brink_runtime::transcript::{read_transcript, render_transcript, write_transcript};
use brink_runtime::transcript_json::{
    TranscriptJson, decode_transcript_json, export_transcript_json,
};
use brink_runtime::{DotNetRng, Step, Story};

fn load(file: &str, source: &str) -> Story<DotNetRng> {
    let output = brink_compiler::compile(file, |_| Ok(source.to_owned()));
    assert!(output.is_ok(), "{:?}\n{source}", output.as_ref().err());
    let output = output.expect("just asserted above");
    let (program, line_tables) = brink_runtime::link(&output.data).expect("link");
    Story::<DotNetRng>::new(Arc::new(program), line_tables)
}

/// The lines up to the next stop, each with its tags after a ` #`.
fn lines(story: &mut Story<DotNetRng>) -> Vec<String> {
    let mut lines = Vec::new();
    for _ in 0..200 {
        match story.continue_single().expect("runtime") {
            Step::Line(line) => lines.push(
                std::iter::once(line.text.trim_end_matches('\n').to_owned())
                    .chain(line.tags.iter().cloned())
                    .collect::<Vec<_>>()
                    .join(" #"),
            ),
            Step::Done | Step::End | Step::Suspended | Step::Choices(_) => return lines,
        }
    }
    lines
}

const F: &str = "a\nb\n~ return \"R\"";

fn play(body: &str, f: &str) -> Vec<String> {
    let source = format!("{body}\n-> END\n\n=== function f() ===\n{f}\n");
    lines(&mut load("story.ink", &source))
}

#[test]
fn each_line_is_its_own_step() {
    assert_eq!(play("{f()}z", F), ["a", "bRz"]);
    assert_eq!(play("x{f()}z", F), ["xa", "bRz"]);
    assert_eq!(play("x {f()} z", F), ["x a", "bR z"]);
    assert_eq!(play("x{f()}\nz", "a\nb"), ["xa", "b", "z"]);
    assert_eq!(play("x{f()}z", "a\nb\nc\n~ return 1"), ["xa", "b", "c1z"]);
}

#[test]
fn a_line_can_hold_several_calls() {
    assert_eq!(play("x{f()}y{f()}z", F), ["xa", "bRya", "bRz"]);
    assert_eq!(play("x{f() == \"R\"}z", F), ["xa", "btruez"]);
    let g = format!("{F}\n\n=== function g() ===\n1{{f()}}2\n3\n~ return \"S\"");
    assert_eq!(play("x{g()}z", &g), ["x1a", "bR2", "3Sz"]);
}

#[test]
fn glue_still_joins() {
    assert_eq!(play("x{f()}z", "a\n<>b\n~ return \"R\""), ["xabRz"]);
    assert_eq!(
        play("p\nx{f()}z", "<>a\nb\n~ return \"R\""),
        ["p", "xa", "bRz"]
    );
    assert_eq!(play("p<>\n{f()}z", F), ["pa", "bRz"]);
    assert_eq!(play("x{f()}<>\nz", F), ["xa", "bRz"]);
}

#[test]
fn blank_lines_stay() {
    assert_eq!(
        play("x{f()}z", "a\n{\"\"}\nb\n~ return \"R\""),
        ["xa", "", "bRz"]
    );
}

#[test]
fn the_callers_tags_go_with_their_side_of_the_line() {
    assert_eq!(play("# p\nx{f()}z # t", F), ["xa #p", "bRz #t"]);
}

#[test]
fn a_chosen_choices_text_is_split_too() {
    let source = format!("* c{{f()}}d\n  -> END\n\n=== function f() ===\n{F}\n");
    let mut story = load("story.ink", &source);
    assert_eq!(lines(&mut story), [""; 0]);
    story.choose(0).expect("one choice");
    assert_eq!(lines(&mut story), ["ca", "bRd"]);
}

/// The text around the call is found again in the active translation, even
/// for lines that were already shown.
#[test]
fn a_translation_can_move_the_text_around_the_call() {
    let source = format!("x {{f()}} z\n-> END\n\n=== function f() ===\n{F}\n");
    let mut story = load("story.ink", &source);
    let mut tables = story.line_tables().to_vec();
    let mut moved = 0;
    for entry in tables.iter_mut().flatten() {
        if let LineContent::Template(parts) = &mut entry.content {
            *parts = vec![
                LinePart::Literal("Z X ".to_owned()),
                LinePart::Slot(0),
                LinePart::Literal(".".to_owned()),
            ];
            moved += 1;
        }
    }
    assert_eq!(moved, 1, "one template in the story");
    let english = lines(&mut story);
    assert_eq!(english, ["x a", "bR z"]);

    story.set_line_tables(tables);
    let rendered = story.resolve_transcript_slice(0..story.transcript_len());
    let rendered: Vec<&str> = rendered.iter().map(|(text, _)| text.as_str()).collect();
    assert_eq!(rendered, ["Z X a", "bR.", ""]);
}

/// Two calls that swap places in a translation: their own lines keep the
/// story's order, and no text is lost or repeated.
#[test]
fn swapped_calls_lose_no_text() {
    let source = "x{f(1)}y{f(2)}z\n-> END\n\n=== function f(n) ===\na{n}\nb{n}\n";
    let mut story = load("story.ink", source);
    let mut tables = story.line_tables().to_vec();
    for entry in tables.iter_mut().flatten() {
        if let LineContent::Template(parts) = &mut entry.content
            && parts.len() == 5
        {
            parts.swap(1, 3);
        }
    }
    assert_eq!(lines(&mut story), ["xa1", "b1ya2", "b2z"]);
    story.set_line_tables(tables);
    let rendered = story.resolve_transcript_slice(0..story.transcript_len());
    let rendered: Vec<&str> = rendered.iter().map(|(text, _)| text.as_str()).collect();
    assert_eq!(rendered, ["xa1", "b1ya2", "b2z", ""]);
}

/// Both kinds of saved transcript keep the lines apart.
#[test]
fn a_saved_transcript_keeps_the_lines() {
    let source = format!("x{{f()}}y{{f()}}z\n-> END\n\n=== function f() ===\n{F}\n");
    let mut story = load("story.ink", &source);
    assert_eq!(lines(&mut story), ["xa", "bRya", "bRz"]);
    let (parts, fragments) = (story.transcript(), story.fragments());
    let program = story.program();
    let expected = story.resolve_transcript_slice(0..story.transcript_len());

    let bytes = write_transcript(parts, program.source_checksum(), fragments);
    let read = read_transcript(&bytes).expect("reads back");
    let json = export_transcript_json(parts, fragments, program.source_checksum());
    let json = serde_json::to_string(&json).expect("writes");
    let json: TranscriptJson = serde_json::from_str(&json).expect("reads back");
    let json = decode_transcript_json(json, program.container_count());
    for (parts, fragments) in [(read.parts, read.fragments), json] {
        let rendered = render_transcript(&parts, program, story.line_tables(), None, &fragments);
        assert_eq!(rendered, expected);
    }
}

/// A line with text of its own comes from where that text is, not from the
/// function as well. A line the function printed whole comes from there.
#[test]
fn each_line_names_its_own_source() {
    let source = "x{f()}z\n-> END\n\n=== function f() ===\na\nb\nc\n~ return 1\n";
    let mut story = load("story.ink", source);
    let mut found = Vec::new();
    while let Step::Line(line) = story.continue_single().expect("runtime") {
        let from = line.source.expect("has a source");
        let range = from.range_start as usize..from.range_end as usize;
        found.push((line.text, &source[range]));
    }
    let found: Vec<(&str, &str)> = found.iter().map(|(t, s)| (t.trim(), s.trim())).collect();
    assert_eq!(found, [("xa", "x{f()}z"), ("b", "b"), ("c1z", "x{f()}z")]);
}

/// Issue #3791: the tags of a line a function printed.
#[test]
fn a_functions_tags_go_with_their_lines() {
    let one = "a # ta\n~ return \"R\"";
    let two = "a # ta\nb # tb\n~ return \"R\"";
    assert_eq!(play("x{f()}z", one), ["xa Rz #ta"]);
    assert_eq!(play("x{f()}z # q", one), ["xa Rz #ta #q"]);
    assert_eq!(play("x{f()}z", two), ["xa #ta", "b Rz #tb"]);
    assert_eq!(play("x{f()}z # q", two), ["xa #ta", "b Rz #tb #q"]);
    assert_eq!(
        play("x{f()}y{f()}z", two),
        ["xa #ta", "b Rya #tb #ta", "b Rz #tb"]
    );
    assert_eq!(play("x{f()}z", "# ta\n~ return \"R\""), ["xRz #ta"]);
    let g = format!("{one}\n\n=== function g() ===\n1{{f()}}2 # tg\n3\n~ return 4");
    assert_eq!(play("x{g()}z", &g), ["x1a R2 #ta #tg", "34z"]);
}

/// A choice shows the tags too, and so does its line once it's chosen.
#[test]
fn a_choices_text_keeps_a_functions_tags() {
    let source = "* x{f()}z # q\n  y\n-> END\n\n=== function f() ===\na # ta\n~ return 1\n";
    let mut story = load("story.ink", source);
    let step = story.continue_single().expect("runtime");
    let Step::Choices(choices) = step else {
        unreachable!("expected choices, got {step:?}");
    };
    assert_eq!(choices[0].text, "xa 1z");
    assert_eq!(choices[0].tags, ["ta", "q"]);
    story.choose(0).expect("choose");
    assert_eq!(lines(&mut story), ["xa 1z #ta #q", "y"]);
}
