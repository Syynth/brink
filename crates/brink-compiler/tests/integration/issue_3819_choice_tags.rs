//! Issues #3819 and #3365: tags at the start of a choice with no text before
//! them are kept, and a choice is the default one only when nothing is in it,
//! tags included. The expected steps are inkjs's (`tools/inkjs-oracle`).

// Integration-test convention across this directory: helpers outside
// `#[test]` fns are not covered by clippy.toml's test carve-out.
#![allow(clippy::expect_used)]

use std::sync::Arc;

use brink_runtime::{DotNetRng, Step, Story};

/// A story of `choice`, another choice and a gather, played with the first
/// shown choice. One entry per step: a line's text and tags as `text #tag`,
/// and the choices as `[text #tag] [..]`.
fn play(choice: &str) -> Vec<String> {
    let source = format!(
        "VAR n = 1\n{choice}\n* other\n- z\n-> END\n=== q ===\nQ\n->->\n=== fin ===\nF\n-> END\n"
    );
    let output = brink_compiler::compile("story.ink", |_| Ok(source.clone()));
    assert!(output.is_ok(), "{:?}\n{source}", output.as_ref().err());
    let data = output.expect("just asserted above").data;
    let (program, line_tables) = brink_runtime::link(&data).expect("link");
    let mut story: Story<DotNetRng> = Story::new(Arc::new(program), line_tables);
    let with_tags = |text: &str, tags: &[String]| {
        tags.iter()
            .fold(text.to_owned(), |shown, tag| shown + "#" + tag)
    };
    let mut steps = Vec::new();
    for _ in 0..100 {
        match story.continue_single().expect("runtime") {
            Step::Line(line) => steps.push(with_tags(&line.text, &line.tags)),
            Step::Choices(choices) => {
                let shown: Vec<_> = choices
                    .iter()
                    .map(|c| format!("[{}]", with_tags(&c.text, &c.tags)))
                    .collect();
                steps.push(shown.concat());
                story.choose(0).expect("choose");
            }
            Step::Done | Step::End | Step::Suspended => break,
        }
    }
    steps
}

fn check(cases: &[(&str, &[&str])]) {
    for (choice, expected) in cases {
        assert_eq!(play(choice), *expected, "{choice}");
    }
}

/// They are on the choice, and on what picking it prints.
#[test]
fn tags_before_the_brackets_are_kept_without_text_before_them() {
    check(&[
        ("* # t [a]", &["[a#t][other]", "\n#t", "z\n"]),
        ("* # t [a] b", &["[a#t][other]", "b\n#t", "z\n"]),
        ("* # t [a # u] b # v", &["[a#t#u][other]", "b\n#t#v", "z\n"]),
        ("* # t [] b", &["[#t][other]", "b\n#t", "z\n"]),
        ("* # t []", &["[#t][other]", "\n#t", "z\n"]),
        ("* {n} # t [a]", &["[a#t][other]", "\n#t", "z\n"]),
        ("* (opt) # t [a]", &["[a#t][other]", "\n#t", "z\n"]),
        ("* # t [a] -> q ->", &["[a#t][other]", "Q\n#t", "z\n"]),
        ("* # t{n} [a]", &["[a#t1][other]", "\n#t1", "z\n"]),
    ]);
}

#[test]
fn a_choice_with_only_tags_is_shown() {
    check(&[
        ("* # t", &["[#t][other]", "\n#t", "z\n"]),
        ("* # t # u", &["[#t#u][other]", "\n#t#u", "z\n"]),
        ("* (opt) # t", &["[#t][other]", "\n#t", "z\n"]),
        ("* # t -> fin", &["[#t][other]", "F\n#t"]),
        ("* [# t]", &["[#t][other]", "z\n"]),
        ("* []# t", &["[][other]", "\n#t", "z\n"]),
    ]);
}

/// `* []` is `* ->` (#3365, ruled 2026-12-28).
#[test]
fn a_choice_with_nothing_in_it_is_the_default() {
    check(&[
        ("* []", &["[other]", "other\n", "z\n"]),
        ("* [/* c */]", &["[other]", "other\n", "z\n"]),
        ("* (opt) []", &["[other]", "other\n", "z\n"]),
        ("* {n} []", &["[other]", "other\n", "z\n"]),
        ("* []-> fin", &["[other]", "other\n", "z\n"]),
    ]);
}

/// A blank after the brackets is text, so these are shown.
#[test]
fn a_blank_in_a_choice_counts_as_text() {
    check(&[
        ("* [] ", &["[][other]", "\n", "z\n"]),
        ("* [ ]", &["[][other]", "z\n"]),
        ("* [] -> fin", &["[][other]", "F\n"]),
    ]);
}
