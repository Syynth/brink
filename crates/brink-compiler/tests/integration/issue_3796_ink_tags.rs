//! Where a tag ends in ink, and which lines can have one (#3796, #3797,
//! #3798). The expected lines are inkjs's (`tools/inkjs-oracle`).

// Integration-test convention across this directory: helpers outside
// `#[test]` fns are not covered by clippy.toml's test carve-out.
#![allow(clippy::expect_used)]

use std::sync::Arc;

use brink_runtime::{DotNetRng, Step, Story};

/// Play `body`, always taking the first choice: each line with its tags
/// after a ` #`, and each choice in brackets.
fn play(body: &str) -> Vec<String> {
    let source = format!(
        "-> s\n=== s ===\n{body}\nw\n-> END\n\
         === k ===\nkk\n-> END\n=== t ===\nkk\n->->\n=== th ===\nkk\n-> DONE\n"
    );
    let output = brink_compiler::compile("story.ink", |_| Ok(source.clone()));
    assert!(output.is_ok(), "{:?}\n{source}", output.as_ref().err());
    let output = output.expect("just asserted above");
    let (program, line_tables) = brink_runtime::link(&output.data).expect("link");
    let mut story = Story::<DotNetRng>::new(Arc::new(program), line_tables);
    let show = |text: &str, tags: &[String]| {
        std::iter::once(text.trim_end_matches('\n'))
            .chain(tags.iter().map(String::as_str))
            .collect::<Vec<_>>()
            .join(" #")
    };
    let mut lines = Vec::new();
    for _ in 0..100 {
        match story.continue_single().expect("runtime") {
            Step::Line(line) => lines.push(show(&line.text, &line.tags)),
            Step::Choices(choices) => {
                lines.push(format!("[{}]", show(&choices[0].text, &choices[0].tags)));
                story.choose(0).expect("choose");
            }
            Step::Done | Step::End | Step::Suspended => return lines,
        }
    }
    lines
}

/// Issue #3798: the space between a value and the `#` isn't part of the tag.
#[test]
fn a_tag_after_a_value() {
    assert_eq!(play("{1} # t"), ["1 #t", "w"]);
    assert_eq!(play("a {1} # t # u"), ["a 1 #t #u", "w"]);
    assert_eq!(play("- {1} # t"), ["1 #t", "w"]);
    assert_eq!(play("{true:x} # t"), ["x #t", "w"]);
    assert_eq!(play("{true: {1} # t}"), ["1 #t", "w"]);
    assert_eq!(play("{true: # t} b"), ["b #t", "w"]);
}

/// Issue #3796: text and a tag on one line of a block.
#[test]
fn a_tag_after_text_in_a_block() {
    for (block, after) in [
        ("{true:\n  LINE\n  z\n}", &["z", "w"][..]),
        ("{true:\n  LINE\n- else:\n  z\n}", &["w"]),
        ("{false:\n  z\n- else:\n  LINE\n  y\n}", &["y", "w"]),
        ("{\n- true:\n  LINE\n  y\n- else: z\n}", &["y", "w"]),
        ("{\n- true: LINE\n  y\n- else: z\n}", &["y", "w"]),
        ("{stopping:\n- LINE\n- b\n}", &["w"]),
        ("{1:\n- 1: LINE\n- else: b\n}", &["w"]),
    ] {
        for (line, shown) in [
            ("a # t", "a #t"),
            ("a # t # u", "a #t #u"),
            ("a {1} b # t", "a 1 b #t"),
            ("{1} # t", "1 #t"),
            ("a # t {2} v # u", "a #t 2 v #u"),
            (r"a \# b # t", "a # b #t"),
            ("a /* c */ # t", "a #t"),
        ] {
            let expected: Vec<&str> = std::iter::once(shown)
                .chain(after.iter().copied())
                .collect();
            assert_eq!(
                play(&block.replace("LINE", line)),
                expected,
                "{block}: {line}"
            );
        }
        assert_eq!(
            play(&block.replace("LINE", "a # t -> k")),
            ["a kk #t"],
            "{block}"
        );
    }
}

/// Issue #3797: a divert ends the tag, and the story goes there.
#[test]
fn a_divert_after_a_tag() {
    assert_eq!(play("a # t -> k"), ["a kk #t"]);
    assert_eq!(play("{1} # t -> k"), ["1 kk #t"]);
    assert_eq!(play("- {1} # t -> k"), ["1 kk #t"]);
    assert_eq!(play("{true: {1} # t -> k}"), ["1 kk #t"]);
    assert_eq!(play("{true:\n  {1} # t -> k\n}"), ["1 kk #t"]);
    assert_eq!(play("{\n- true: {1} # t -> k\n}"), ["1 kk #t"]);
    assert_eq!(play("a # t ... -> k"), ["a kk #t ..."]);
    assert_eq!(play("a # {1} -> k"), ["a kk #1"]);
    assert_eq!(play("a # t -> t ->"), ["a kk #t", "w"]);
    assert_eq!(play("a # t <- th"), ["a kk #t", "w"]);
    assert_eq!(play("# t -> k"), ["kk #t"]);
    assert_eq!(play("# t # u -> k"), ["kk #t #u"]);
    assert_eq!(play("# t <- th"), ["kk #t", "w"]);
    assert_eq!(play("- a # t -> k"), ["a kk #t"]);
    assert_eq!(play("- # t -> k"), ["kk #t"]);
    assert_eq!(play("{true: a # t -> k}"), ["a kk #t"]);
    assert_eq!(play("{true: a # t -> t ->}"), ["a kk #t", "w"]);
    assert_eq!(play("{false: a | b # t -> k}"), ["b kk #t"]);
    assert_eq!(play("* a # t -> k"), ["[a #t]", "a kk #t"]);
    assert_eq!(play("* a # t <- th"), ["[a #t]", "a kk #t", "w"]);
    // Escaped, or not an arrow.
    assert_eq!(play(r"a # t \-> k"), ["a #t -> k", "w"]);
    assert_eq!(play("a # t - > k"), ["a #t - > k", "w"]);
}

/// `->->` after a tag leaves the tunnel.
#[test]
fn a_tunnel_return_after_a_tag() {
    let body = "a -> q ->\nw\n-> END\n=== q ===\nb # t ->->\nwrong";
    assert_eq!(play(body), ["a b #t", "w"]);
}

/// A comment is no part of a tag.
#[test]
fn a_comment_after_a_tag() {
    assert_eq!(play("a # t // c"), ["a #t", "w"]);
    assert_eq!(play("a # t /* c */"), ["a #t", "w"]);
    assert_eq!(play("a # t /* c */ u"), ["a #t u", "w"]);
    assert_eq!(play("a # t /* c */ -> k"), ["a kk #t"]);
    assert_eq!(play("{true: a /* c */ # t}"), ["a #t", "w"]);
    assert_eq!(play("* a # t // c"), ["[a #t]", "a #t", "w"]);
    assert_eq!(play(r"a # http:\/\/x"), ["a #http://x", "w"]);
}

/// A `{…}` is a value in the tag of an inline branch too.
#[test]
fn a_value_in_the_tag_of_an_inline_branch() {
    assert_eq!(play("{true: a # t {2} v}"), ["a #t 2 v", "w"]);
    assert_eq!(play("{false: a | a # t {2} v # u}"), ["a #t 2 v #u", "w"]);
}
