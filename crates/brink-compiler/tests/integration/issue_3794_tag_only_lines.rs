//! Issue #3794: a tag on a line of its own, with only choices or the end
//! after it, gets a step of its own with empty text. The expected steps are
//! inkjs's (`tools/inkjs-oracle`), for the `.brink` file too.

// Integration-test convention across this directory: helpers outside
// `#[test]` fns are not covered by clippy.toml's test carve-out.
#![allow(clippy::expect_used)]

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use brink_format::{StoryData, Value};
use brink_runtime::{DotNetRng, Step, Story};

fn story(data: &StoryData) -> Story<DotNetRng> {
    let (program, line_tables) = brink_runtime::link(data).expect("link");
    Story::new(Arc::new(program), line_tables)
}

/// Every line's exact text and its tags, always taking the first choice.
fn steps(data: &StoryData) -> Vec<(String, Vec<String>)> {
    let mut story = story(data);
    let mut steps = Vec::new();
    for _ in 0..100 {
        match story.continue_single().expect("runtime") {
            Step::Line(line) => steps.push((line.text, line.tags)),
            Step::Choices(_) => story.choose(0).expect("choose"),
            Step::Done | Step::End | Step::Suspended => return steps,
        }
    }
    steps
}

fn compile_ink(body: &str) -> StoryData {
    let source = format!(
        "VAR n = 1\n-> s\n=== s ===\n{body}\n- -> END\n\
         === q ===\nQ\n->->\n=== function f() ===\n~ return\n\
         === function sound() ===\n<> # t\n"
    );
    let output = brink_compiler::compile("story.ink", |_| Ok(source.clone()));
    assert!(output.is_ok(), "{:?}\n{source}", output.as_ref().err());
    output.expect("just asserted above").data
}

type Expected<'a> = &'a [(&'a str, &'a [&'a str])];

fn owned(expected: Expected) -> Vec<(String, Vec<String>)> {
    expected
        .iter()
        .map(|(text, tags)| {
            (
                (*text).to_owned(),
                tags.iter().map(|t| (*t).to_owned()).collect(),
            )
        })
        .collect()
}

fn check(cases: &[(&str, Expected)]) {
    for (body, expected) in cases {
        assert_eq!(steps(&compile_ink(body)), owned(expected), "{body}");
    }
}

/// The same for a `.brink` file, which is read from disk.
fn check_brink(cases: &[(&str, Expected)]) {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    for (body, expected) in cases {
        let dir = std::env::temp_dir().join(format!(
            "brink-issue-3794-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).expect("temp dir");
        let entry = dir.join("main.brink");
        let source = format!("flow main() {{\n{body}\n-> END\n}}\nflow q() {{\nQ\nreturn\n}}\n");
        std::fs::write(&entry, source).expect("write");
        let output = brink_compiler::compile_path(&entry);
        std::fs::remove_dir_all(&dir).ok();
        assert!(output.is_ok(), "{:?}\n{body}", output.as_ref().err());
        let data = output.expect("just asserted above").data;
        assert_eq!(steps(&data), owned(expected), "{body}");
    }
}

/// In `.brink` too, a line of only tags adds no line of its own: its tags go
/// to the next text.
#[test]
fn brink_tags_before_more_text_go_to_that_text() {
    check_brink(&[
        ("#later\nmore", &[("more\n", &["later"])]),
        (
            "Hello\n#later\nmore",
            &[("Hello\n", &[]), ("more\n", &["later"])],
        ),
        (
            "Hello\n#later\n#two\nmore",
            &[("Hello\n", &[]), ("more\n", &["later", "two"])],
        ),
        (
            "Hello\n#later\n-> q ->\nz",
            &[("Hello\n", &[]), ("Q\n", &["later"]), ("z\n", &[])],
        ),
    ]);
}

#[test]
fn tags_before_a_stop_get_their_own_step() {
    check(&[
        (
            "Hello\n# later\n* [x] y",
            &[("Hello\n", &[]), ("", &["later"]), ("y\n", &[])],
        ),
        (
            "Hello # s\n# later\n* [x] y",
            &[("Hello\n", &["s"]), ("", &["later"]), ("y\n", &[])],
        ),
        (
            "Hello\n# later\n# more\n* [x] y",
            &[("Hello\n", &[]), ("", &["later", "more"]), ("y\n", &[])],
        ),
        ("Hello\n# later", &[("Hello\n", &[]), ("", &["later"])]),
        (
            "Hello\n# later\n-> DONE",
            &[("Hello\n", &[]), ("", &["later"])],
        ),
    ]);
}

/// More text, or glue, still takes the tags.
#[test]
fn tags_before_more_text_go_to_that_text() {
    check(&[
        (
            "Hello\n# later\n-> q ->",
            &[("Hello\n", &[]), ("Q\n", &["later"])],
        ),
        (
            "Hello\n# later\n<> z\n* [x] y",
            &[("Hello\n", &[]), ("z\n", &["later"]), ("y\n", &[])],
        ),
        (
            "Hello <>\n# later\n* [x] y",
            &[("Hello", &["later"]), ("y\n", &[])],
        ),
    ]);
}

/// A line break right after a tag is kept.
#[test]
fn a_line_break_after_a_tag_is_kept() {
    check(&[
        (
            "Hello\n{true: # later}\n* [x] y",
            &[("Hello\n", &[]), ("\n", &["later"]), ("y\n", &[])],
        ),
        (
            "Hello\n# later\n{f()}\n* [x] y",
            &[("Hello\n", &[]), ("\n", &["later"]), ("y\n", &[])],
        ),
    ]);
}

/// The tag finishes the line before it, so that line is delivered before
/// the code after the tag runs.
#[test]
fn a_tag_finishes_the_line_before_it() {
    let mut story = story(&compile_ink("Hello\n# later\n~ n = 2\n* [x] y"));
    assert!(matches!(story.continue_single(), Ok(Step::Line(l)) if l.text == "Hello\n"));
    assert_eq!(story.variable("n"), Some(&Value::Int(1)));
    assert!(matches!(story.continue_single(), Ok(Step::Line(l)) if l.tags == ["later"]));
    assert_eq!(story.variable("n"), Some(&Value::Int(2)));
}

#[test]
fn brink_tags_before_a_stop_get_their_own_step() {
    check_brink(&[
        (
            "Hello\n#later\n{?\n* [x] y\n}",
            &[("Hello\n", &[]), ("", &["later"]), ("y\n", &[])],
        ),
        ("Hello\n#later", &[("Hello\n", &[]), ("", &["later"])]),
    ]);
}

/// A gather with only tags is a line of only tags too.
#[test]
fn a_gather_with_only_tags_adds_no_line() {
    check(&[
        (
            "Hello\n- # later\nmore",
            &[("Hello\n", &[]), ("more\n", &["later"])],
        ),
        ("- # later\nmore", &[("more\n", &["later"])]),
        ("Hello\n- # later", &[("Hello\n", &[]), ("", &["later"])]),
        (
            "* [x] y\n- (g) # a\n- # b\nmore",
            &[("y\n", &[]), ("more\n", &["a", "b"])],
        ),
    ]);
}

/// Issue #3818: a tag between `<>` and the next text doesn't keep the glue
/// alive after that text. ink's does, and swallows every line break up to the
/// next stop (`A HiThere`). RULED: brink keeps them.
#[test]
fn a_tag_does_not_keep_glue_alive() {
    check(&[
        ("A <>\nHi\nThere", &[("A Hi\n", &[]), ("There\n", &[])]),
        (
            "A <>\n# t\nHi\nThere",
            &[("A Hi\n", &["t"]), ("There\n", &[])],
        ),
    ]);
}

/// Issue #3793: a space between `<>` and a tag shows before the next text, as
/// in ink.
#[test]
fn a_space_between_glue_and_a_tag_counts() {
    let spaced: Expected = &[("x a\n", &["t"])];
    let joined: Expected = &[("xa\n", &["t"])];
    check(&[
        ("x<> # t\na", spaced),
        ("x <># t\na", spaced),
        ("x <> # t\na", spaced),
        ("x<> /* c */# t\na", spaced),
        ("x<># t\na", joined),
        ("- x<> # t\na", spaced),
        ("x{n:<> # t}\na", spaced),
        ("{n:\nx<> # t\na\n}", spaced),
        ("{\n- n: x<> # t\na\n}", spaced),
        ("x<> # t\n-> q ->", &[("x Q\n", &["t"])]),
        ("x\n<> # t\na", spaced),
        ("x\n<># t\na", joined),
        // A function that only sends a tag, called in each way.
        ("x{sound()}\na", spaced),
        ("x\n~ sound()\na", spaced),
        ("x\n{sound()}a", spaced),
    ]);
    check_brink(&[
        ("x<> #t\na", spaced),
        ("x <>#t\na", spaced),
        ("x<>#t\na", joined),
    ]);
}
