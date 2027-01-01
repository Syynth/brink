#![expect(clippy::expect_used, reason = "test harness")]

//! A multi-line `{…}` block inside other text, such as a choice's or a
//! string's (#3924). The expected output is what inkjs gives.

use std::sync::Arc;

use brink_runtime::{DotNetRng, Step, Story};

/// Plays the story, picking the first choice each time. Gives what it prints,
/// and the text of every choice it offers.
fn play(source: &str) -> (String, Vec<String>) {
    let compiled = brink_compiler::compile("t.ink", |_| Ok(source.to_owned()));
    assert!(compiled.is_ok(), "{source}: {compiled:?}");
    let data = compiled.expect("just asserted above").data;
    let (program, lines) = brink_runtime::link(&data).expect("a compiled story links");
    let mut story = Story::<DotNetRng>::new(Arc::new(program), lines);
    let (mut text, mut choices) = (String::new(), Vec::new());
    for _ in 0..16 {
        let steps = story.continue_maximally();
        assert!(steps.is_ok(), "{source}: {steps:?}");
        let steps = steps.expect("just asserted above");
        text.extend(steps.iter().map(Step::text));
        let Some(Step::Choices(offered)) = steps.last() else {
            break;
        };
        choices.extend(offered.iter().map(|choice| choice.text.clone()));
        story.choose(0).expect("there is a first choice");
    }
    (text, choices)
}

fn plays(source: &str, text: &str, choices: &[&str]) {
    let (printed, offered) = play(source);
    assert_eq!(printed, text, "{source}");
    assert_eq!(offered, choices, "{source}");
}

/// ink takes the spaces off a line when it prints it, and not before.
#[test]
fn a_string_keeps_the_spaces_around_a_line_break() {
    plays(
        "~ temp s = \"a {true:\n  - y\n  } b\"\n\
         {s ? \"a \": has|no} {s ? \" b\": has|no}\n[{s}]\n-> END\n",
        "has has\n[a\ny\nb]\n",
        &[],
    );
}
