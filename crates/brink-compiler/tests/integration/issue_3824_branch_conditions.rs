//! Issue #3824: what a branch starts with is its condition only if it's an
//! expression followed by `:`. The expected text is inkjs's
//! (`tools/inkjs-oracle`).

// Integration-test convention across this directory: helpers outside
// `#[test]` fns are not covered by clippy.toml's test carve-out.
#![allow(clippy::expect_used)]

use std::sync::Arc;

use brink_runtime::{DotNetRng, Step, Story};

/// Everything a story of `body` prints.
fn play(body: &str) -> String {
    let source = format!(
        "VAR v = -1\nVAR w = 2\n{body}\n-> END\n=== function f(x)\n~ return x\n=== q\n-> END\n"
    );
    let output = brink_compiler::compile("story.ink", |_| Ok(source.clone()));
    assert!(output.is_ok(), "{:?}\n{source}", output.as_ref().err());
    let data = output.expect("just asserted above").data;
    let (program, line_tables) = brink_runtime::link(&data).expect("link");
    let mut story: Story<DotNetRng> = Story::new(Arc::new(program), line_tables);
    let mut text = String::new();
    for _ in 0..100 {
        match story.continue_single().expect("runtime") {
            Step::Line(line) => text += &line.text,
            _ => break,
        }
    }
    text
}

/// Which branch of `{switch: - 5: five  - <case> same  - else: other}` runs.
fn check_cases(cases: &[(&str, &str, &str)]) {
    for (switch, case, expected) in cases {
        let body = format!("{{{switch}:\n- 5: five\n- {case} same\n- else: other\n}}");
        assert_eq!(play(&body), format!("{expected}\n"), "{switch}, {case}");
    }
}

#[test]
fn a_case_can_start_with_a_minus() {
    check_cases(&[
        ("v", "-1:", "same"),
        ("w", "-1:", "other"),
        ("v", "- 1:", "same"),
        ("v", "-(1):", "same"),
        ("v", "-1 + 0:", "same"),
        ("v", "-w + 1:", "same"),
        ("w", "-v + 1:", "same"),
        ("v", "-f(1):", "same"),
        ("w", "-f(1):", "other"),
    ]);
}

#[test]
fn a_condition_can_start_with_a_minus() {
    assert_eq!(play("{\n- -v == 5: five\n- -v == 1: one\n}"), "one\n");
    assert_eq!(
        play("{\n- -v:\n  one\n  more\n- else: other\n}"),
        "one\nmore\n"
    );
}

#[test]
fn text_with_a_colon_is_not_a_condition() {
    for text in ["He said: no", "He said: no: yes", "it is 8:30 am", "w x: y"] {
        let body = format!("{{\n- v == 1: one\n- {text}\n}}");
        assert_eq!(play(&body), format!("{text}\n"));
    }
}

#[test]
fn text_with_a_colon_on_one_line_is_a_sequence_when_it_has_a_bar() {
    for (inner, expected) in [
        ("He said: no|yes", "He said: no"),
        ("it is 8:30|it is 9:30", "it is 8:30"),
        ("a b: c||d", "a b: c"),
        ("{w}: a|b", "2: a"),
        ("a b: {w: x|y}|z", "a b: x"),
    ] {
        assert_eq!(
            play(&format!("{{{inner}}}")),
            format!("{expected}\n"),
            "{inner}"
        );
    }
}

#[test]
fn a_real_condition_on_one_line_still_is_one() {
    for (inner, expected) in [
        ("w: a|b", "a"),
        ("-w: a|b", "a"),
        ("w == 3: a|b", "b"),
        ("w: a: b|c", "a: b"),
        ("w == 1 || v: a|b", "a"),
        ("\"a: b\" == \"c\": a|b", "b"),
        ("f(w): {w: x|y}|z", "x"),
    ] {
        assert_eq!(
            play(&format!("{{{inner}}}")),
            format!("{expected}\n"),
            "{inner}"
        );
    }
}
