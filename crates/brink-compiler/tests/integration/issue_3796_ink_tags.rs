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
