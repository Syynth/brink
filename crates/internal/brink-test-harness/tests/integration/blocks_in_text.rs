#![expect(clippy::expect_used, reason = "test harness")]

//! A multi-line `{…}` block inside other text, such as a choice's or a
//! string's (#3924). The expected output is what inkjs gives.

use std::sync::Arc;

use brink_runtime::{DotNetRng, Step, Story};
use brink_test_harness::corpus::compile_source_to_inkb;

/// Plays the story, picking the first choice each time. Gives what it prints,
/// and the text of every choice it offers.
fn play(file: &str, source: &str) -> (String, Vec<String>) {
    let compiled = compile_source_to_inkb("blocks-in-text", file, source);
    assert!(compiled.is_ok(), "{source}: {:?}", compiled.err());
    let (data, _) = compiled.expect("just asserted above");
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
    let (printed, offered) = play("t.ink", source);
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

/// The text before the block used to move past the block's first break, and
/// past whatever else the branch did before its first text (#3934).
#[test]
fn a_block_inside_an_inline_branch_keeps_its_lines() {
    for (line, text) in [
        ("{true:a {stopping:\n- y\n} b|c} d", "Hi a\ny\nb d\n"),
        ("{&a {true:\n- y\n}|c}", "Hi a\ny\n"),
        ("{true:{stopping:\n- y\n}|c} d", "Hi\ny\nd\n"),
        ("{true:a {true:{true:\n- y\n} e|f} b|c}", "Hi a\ny\ne b\n"),
        ("{true:a {false:\n- y\n} b|c} d", "Hi a b d\n"),
        ("{true:a {stopping:\n- y\nz\n} b|c} d", "Hi a\ny\nz\nb d\n"),
        // Nothing moves past what the branch prints first or last.
        (
            "{true:a {stopping:\n- {true:\nq\n}\nz\n} b|c} d",
            "Hi a\nq\nz\nb d\n",
        ),
        ("{true:a {stopping:\n- ~ f()\n} b|c} d", "Hi a\nin f\nb d\n"),
        (
            "{true:a {stopping:\n- y\n-> t ->\n} b|c} d",
            "Hi a\ny\nin t\nb d\n",
        ),
        ("{true:a {stopping:\n- y\n-> k\n} b|c} d", "Hi a\ny\nin k\n"),
    ] {
        plays(
            &format!(
                "Hi {line}\n-> END\n== t\nin t\n->->\n== k\nin k\n-> END\n\
                 == function f\nin f\n~ return\n"
            ),
            text,
            &[],
        );
    }
}

/// Each part of the line is worked out where it stands.
#[test]
fn values_around_a_block_inside_an_inline_branch_keep_their_order() {
    plays(
        "VAR n = 0\n{up()} {true:a {up()} {true:\n- y {up()}\n} {up()}|c} {up()}\n-> END\n\
         == function up\n~ n++\n~ return n\n",
        "1 a 2\ny 3\n4 5\n",
        &[],
    );
}

#[test]
fn a_tag_after_a_block_inside_an_inline_branch_is_on_the_last_line() {
    let compiled = brink_compiler::compile("t.ink", |_| {
        Ok("Hi {true:a {stopping:\n- y #one\n} b|c} d #two\n-> END\n".to_owned())
    })
    .expect("the story compiles");
    let (program, lines) = brink_runtime::link(&compiled.data).expect("a compiled story links");
    let mut story = Story::<DotNetRng>::new(Arc::new(program), lines);
    let steps = story.continue_maximally().expect("the story plays");
    let printed: Vec<_> = steps
        .iter()
        .filter_map(|step| match step {
            Step::Line(line) => Some((line.text.trim_end(), line.tags.join(","))),
            _ => None,
        })
        .collect();
    assert_eq!(
        printed,
        [
            ("Hi a", String::new()),
            ("y", "one".to_owned()),
            ("b d", "two".to_owned())
        ]
    );
}

/// An arm over several lines starts on the line it is in, unlike ink's.
#[test]
fn a_line_of_brink_text_keeps_the_order_of_its_branch() {
    for (line, text) in [
        ("{if true {\ny\n}} b", "Hi y b\n"),
        ("{if true {\ny\nz\n}} b", "Hi y\nz b\n"),
        ("{if true {\n{if true: q}\nz\n}} b", "Hi q\nz b\n"),
        ("{if true {\n~ f()\nz\n}} b", "Hi in f\nz b\n"),
    ] {
        let (printed, _) = play(
            "main.brink",
            &format!("fn f() {{\n> in f\n}}\nflow main() {{\nHi {line}\n-> END\n}}\n"),
        );
        assert_eq!(printed, text, "{line}");
    }
}

/// Only a sequence's empty branch leaves the line whole. A condition's breaks
/// it, as in ink.
#[test]
fn an_empty_branch_of_a_sequence_has_no_line_break() {
    for (line, text) in [
        ("{stopping:\n-\n- y\n} b", "Hi b\n"),
        ("{cycle:\n- // nothing\n- y\n} b", "Hi b\n"),
        ("{true:a {stopping:\n-\n} b|c} d", "Hi a b d\n"),
        ("{true:\n- else: q\n} b", "Hi\nb\n"),
        ("{\n- true:\n- else: q\n} b", "Hi\nb\n"),
    ] {
        plays(&format!("Hi {line}\n-> END\n"), text, &[]);
    }
}

/// This was a syntax error (#3933).
#[test]
fn the_first_part_of_an_inline_sequence_can_hold_a_block() {
    for (line, text) in [
        ("{a {stopping:\n- y\n} b|c} d", "Hi a\ny\nb d\n"),
        ("{{true:\n- y\n}|c} d", "Hi\ny\nd\n"),
        ("{He said: {stopping:\n- y\n}|c} d", "Hi He said:\ny\nd\n"),
        ("{\"x {stopping:\n- y\n}\"|c} d", "Hi \"x\ny\n\" d\n"),
        ("{{a {stopping:\n- y\n}|b}|c} d", "Hi a\ny\nd\n"),
    ] {
        plays(&format!("Hi {line}\n-> END\n"), text, &[]);
    }
    plays(
        "* Hi {a {stopping:\n- y\n}|c} d\n- -> END\n",
        "Hi c d\n",
        &["Hi a \ny\n d"],
    );
}

/// This was an `E059` error (#3951).
#[test]
fn a_block_in_a_block_works_in_a_choice_and_a_string() {
    let block = "{true:\n{stopping:\n- y\n}\nz\n}";
    plays(
        &format!("* Hi {block} b\n- -> END\n"),
        "Hi\ny\nz\nb\n",
        &["Hi \ny\nz\n b"],
    );
    plays(
        &format!("~ temp s = \"Hi {block} b\"\n{{s}}\n-> END\n"),
        "Hi\ny\nz\nb\n",
        &[],
    );
}

/// This crashed a debug build and lost the text in a release build (#3954).
#[test]
fn a_divert_out_of_a_choices_text_or_a_string_prints_the_text_so_far() {
    let end = "\n-> END\n== k\nkk\n-> END\n";
    for (line, text) in [
        ("* Hi {true:\n-> k\n} b\n* Two\n-", "Hi\nkk\n"),
        ("Top.\n* Hi {true:\n-> k\n} b\n-", "Top.\nHi\nkk\n"),
        ("Top.\n* Hi {true:\n-> DONE\n} b\n-", "Top.\nHi\n"),
        ("Top.\n* Hi {true:\n-> END\n} b\n-", "Top.\nHi\n"),
        ("~ temp s = \"A {true:-> k} b\"\n{s}", "A kk\n"),
    ] {
        plays(&format!("{line}{end}"), text, &[]);
    }
}

/// A tunnel comes back, so the choice's text goes on after it.
#[test]
fn a_tunnel_in_a_choices_text_is_part_of_it() {
    plays(
        "* Hi {true:\n-> t ->\n} b\n- -> END\n== t\nkk\n-> u\n== u\nuu\n->->\n",
        "Hi\nkk\nuu\nb\n",
        &["Hi \nkk\nuu\n b"],
    );
}

/// The text before the string was lost (#3958).
#[test]
fn a_divert_out_of_a_string_in_a_line_keeps_the_text_before_it() {
    let end = "\n-> END\n== k\nkk\n-> END\n== function f(x)\n~ return x\n";
    for (line, text) in [
        ("Top {\"q {true:-> k} r\"} z", "Top q kk\n"),
        ("Top {1 + 1} {\"q {true:-> k} r\"} z", "Top 2 q kk\n"),
        ("Top {\"q\" + \"{true:-> k}\"} z", "Top kk\n"),
        ("Top {f(\"q {true:-> k} r\")} z", "Top q kk\n"),
        ("Top {\"q {\"in {true:-> k} r\"} s\"} z", "Top q in kk\n"),
        ("{a|b} Top {\"q {true:-> k} r\"} z", "a Top q kk\n"),
        ("Top {\"q {true:-> END} r\"} z", "Top q"),
        ("Top {\"q {false:-> k} r\"} z", "Top q r z\n"),
        ("One\n<> Top {\"q {true:-> k} r\"} z<>", "One Top q kk\n"),
    ] {
        plays(&format!("{line}{end}"), text, &[]);
    }
}
