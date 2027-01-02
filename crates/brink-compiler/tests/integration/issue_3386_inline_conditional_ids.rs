//! Issue #3386: three inline conditionals on one content line collided on
//! a `DefinitionId` (E060). Lifting nests the line's constructs, and a
//! clone's id was re-derived from `(original, host branch index)` with
//! branch 0 as the identity — so across two lift levels the clone at
//! (0, 1) and the clone at (1, 0) both derived to the same id. The salt
//! now mixes the lifting construct's own identity in (`lift_salt`), and
//! these cases compile real ink and play it against the C# reference's
//! output. Found by the story-level generator's expressions tier (#3378).

// Integration-test convention across this directory: helpers outside
// `#[test]` fns are not covered by clippy.toml's test carve-out.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use std::sync::Arc;

use brink_runtime::{DotNetRng, Step, Story};

/// Compile one in-memory file, play it choosing `choices` in order, and
/// return every line of text.
fn play(source: &str, choices: &[usize]) -> Vec<String> {
    let output = brink_compiler::compile("story.ink", |_| Ok(source.to_owned()));
    assert!(
        output.is_ok(),
        "compile failed: {:?}\n{source}",
        output.as_ref().err()
    );
    let output = output.expect("just asserted above");
    let (program, line_tables) = brink_runtime::link(&output.data).expect("link");
    let mut story = Story::<DotNetRng>::new(Arc::new(program), line_tables);
    let mut lines = Vec::new();
    let mut picks = choices.iter().copied();
    for _ in 0..200 {
        match story.continue_single().expect("runtime") {
            Step::Line(l) => lines.push(l.text.trim().to_owned()),
            Step::Choices(_) => {
                let pick = picks.next().expect("more choices offered than supplied");
                story.choose(pick).expect("choose");
            }
            Step::Done | Step::End | Step::Suspended => return lines,
        }
    }
    panic!("story did not reach a terminal step in 200 steps");
}

#[test]
fn three_inline_conditionals_on_one_line_compile_and_play() {
    let src = "-> a\n=== a ===\n{false:p}{true:q|r}{true:s}\n-> END\n";
    assert_eq!(play(src, &[]), vec!["qs"]);
}

#[test]
fn four_inline_conditionals_on_one_line_compile_and_play() {
    let src = "-> a\n=== a ===\n{true:p|x}{false:q|r}{true:s|y}{false:t|z}\n-> END\n";
    assert_eq!(play(src, &[]), vec!["prsz"]);
}

#[test]
fn three_inline_conditionals_inside_a_choice_in_a_gather() {
    let src = "-> a\n=== a ===\n+ [x]\n    body\n-\n* [a]\n    {false:p}{true:q|r}{true:s}\n    -> END\n+ -> END\n";
    assert_eq!(play(src, &[0, 0]), vec!["body", "qs"]);
}

/// Play a story, always picking the first choice, and return the text and tags
/// of every line and choice.
fn play_with_tags(source: &str) -> Vec<(String, String)> {
    let output = brink_compiler::compile("story.ink", |_| Ok(source.to_owned()));
    assert!(
        output.is_ok(),
        "compile failed: {:?}\n{source}",
        output.as_ref().err()
    );
    let output = output.expect("just asserted above");
    let (program, line_tables) = brink_runtime::link(&output.data).expect("link");
    let mut story = Story::<DotNetRng>::new(Arc::new(program), line_tables);
    let mut seen = Vec::new();
    for _ in 0..200 {
        match story.continue_single().expect("runtime") {
            Step::Line(l) => seen.push((l.text.trim().to_owned(), l.tags.join(", "))),
            Step::Choices(choices) => {
                for c in &choices {
                    seen.push((format!("* {}", c.text), c.tags.join(", ")));
                }
                story.choose(0).expect("choose");
            }
            Step::Done | Step::End | Step::Suspended => return seen,
        }
    }
    panic!("story did not reach a terminal step in 200 steps");
}

/// Issue #3995: each line is copied for its condition, and each copy has a
/// variant per branch of `{b|c}`. All variants of a copy share its tag (or
/// string), so the alternative in there is one container. It counts visits
/// together with the other copies. The expected output is ink's.
#[test]
fn an_alternative_in_the_tag_of_a_copied_line_compiles_and_counts() {
    let src = "\
VAR n = 0
VAR odd = false
-> round
== round
~ n = n + 1
~ odd = not odd
{odd:a} {b|c} d # {e|f|g}
{odd:a|z} {&b|c} d # mood {!e|f} # {odd:x {&p|q}}
{odd:a} {b|c} d {\"say {e|f|g}\"}
{n < 4: -> round}
* go {odd:a} {b|c} d # {e|f}
- -> END
";
    let expected = [
        ("a b d", "e"),
        ("a b d", "mood e, x p"),
        ("a b d say e", ""),
        ("c d", "f"),
        ("z c d", "mood f"),
        ("c d say f", ""),
        ("a c d", "g"),
        ("a b d", "mood, x q"),
        ("a c d say g", ""),
        ("c d", "g"),
        ("z c d", "mood"),
        ("c d say g", ""),
        ("* go  b d", "e"),
        ("go c d", "f"),
    ];
    let seen = play_with_tags(src);
    let seen: Vec<_> = seen.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
    assert_eq!(seen, expected);
}
