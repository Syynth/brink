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

#[test]
fn each_branch_of_a_sequence_in_a_choice_starts_on_a_new_line() {
    for kind in ["stopping:", "cycle:", "shuffle:", "&"] {
        plays(
            &format!("* C {{{kind}\n  - y\n  }}\n- -> END\n"),
            "C\ny\n",
            &["C \ny\n"],
        );
    }
    // Showing the choice was the once.
    plays("* C {once:\n  - y\n  }\n- -> END\n", "C\n", &["C \ny\n"]);
    plays("* C[] {stopping:\n  - y\n  }\n- -> END\n", "C\ny\n", &["C"]);
    plays(
        "* C {stopping:\n  - y\n  - z\n  } tail\n- -> END\n",
        "C\nz\ntail\n",
        &["C \ny\n tail"],
    );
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

#[test]
fn a_block_of_conditions_in_text_is_kept() {
    plays(
        "* C {\n  - false: y\n  - else: n\n  }\n- -> END\n",
        "C\nn\n",
        &["C \nn\n"],
    );
    plays(
        "~ temp s = \"a{\n  - true: y\n  }b\"\n{s}\n-> END\n",
        "a\ny\nb\n",
        &[],
    );
}

#[test]
fn a_switch_in_text_picks_the_branch_that_matches() {
    let switch = "{e:\n  - 1: one\n  - 2: two\n  - else: other\n  }";
    for (e, word) in [(1, "one"), (2, "two"), (7, "other")] {
        plays(
            &format!("VAR e = {e}\n* C {switch}\n- -> END\n"),
            &format!("C\n{word}\n"),
            &[&format!("C \n{word}\n")],
        );
        plays(
            &format!("VAR e = {e}\n~ temp s = \"a{switch}\"\n{{s}}\n-> END\n"),
            &format!("a\n{word}\n"),
            &[],
        );
    }
}

/// The turns since a knot have to be counted when only a switch asks for them.
#[test]
fn a_switch_can_be_on_the_turns_since_a_knot() {
    let switch = "{TURNS_SINCE(-> a):\n  - 0: now\n  - else: never\n  }";
    plays(&format!("-> a\n== a\n{switch}\n-> END\n"), "now\n", &[]);
    plays(
        &format!("-> a\n== a\n* C[ {switch}]\n- -> END\n"),
        "C\n",
        &["C \nnow\n"],
    );
}
