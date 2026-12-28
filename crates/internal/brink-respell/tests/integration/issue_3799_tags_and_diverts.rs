//! Tags on a line that ends in a divert, and an arrow in a tag, from ink to
//! `.brink` (issue #3799). A divert ends a tag in both. And an arrow in text
//! (issue #3809).

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use brink_respell::respell_ink_source;

#[test]
fn tags_and_diverts_play_the_same_after_the_respell() {
    let ink = "-> start\n\
               === start ===\n\
               One. # a # b -> back ->\n\
               Two. # x \\-> y\n\
               - (named) Three. # c -> done\n\
               === back ===\n\
               Back.\n\
               ->->\n\
               === done ===\n\
               Done.\n\
               -> END\n";
    let brink = respell_ink_source(ink).expect("respells");
    for line in ["#a #b -> back ->", "#x \\-> y", "#c -> done"] {
        assert!(brink.contains(line), "no `{line}` in:\n{brink}");
    }

    let config = brink_test_harness::ExploreConfig::default();
    let episodes = brink_test_harness::corpus::explore_from_brink_native(&brink, &config);
    assert!(episodes.is_ok(), "{:?}\n{brink}", episodes.as_ref().err());
    let episodes = episodes.expect("just asserted above");
    let lines: Vec<_> = episodes[0]
        .steps
        .iter()
        .map(|s| (s.text.trim_end(), s.tags.join(",")))
        .collect();
    // inkjs's lines for the ink source.
    assert_eq!(
        lines,
        [
            ("One. Back.", "a,b".to_owned()),
            ("Two.", "x -> y".to_owned()),
            ("Three. Done.", "c".to_owned()),
        ]
    );
}

#[test]
fn an_arrow_in_text_stays_text() {
    for (ink, brink) in [
        ("A \\-> b.", "A \\-> b."),
        ("A -\\> b.", "A \\-> b."),
        ("A \\-\\> b.", "A \\-> b."),
        ("A \\->\\-> b.", "A \\->\\-> b."),
        ("* A \\-> b", "* A \\-> b"),
        ("A - > b", "A - > b"),
    ] {
        let out = respell_ink_source(&format!("-> s\n=== s ===\n{ink}\n-> END\n"));
        let out = out.expect("respells");
        assert!(out.contains(&format!("  {brink}")), "{ink}:\n{out}");
    }
}

/// A bare `}` would close the flow.
#[test]
fn a_closing_brace_in_text_stays_text() {
    let source = |line| format!("-> s\n=== s ===\n{line}\n-> END\n");
    let out = respell_ink_source(&source("A \\{b\\} c")).expect("respells");
    assert!(out.contains("  A \\{b\\} c\n"), "{out}");
    // A tag has no way to write one.
    assert!(respell_ink_source(&source("A # b \\} c")).is_err());
}

/// ink shows a space for `a-> b`. `.brink` doesn't, so it is written out.
#[test]
fn a_divert_right_after_text_gets_a_space() {
    let ink = "-> s\n=== s ===\na-> b ->\n{c()}d-> b ->\n-> END\n\
               === b ===\nB.\n->->\n=== function c() ===\n~ return 1\n";
    let out = respell_ink_source(ink).expect("respells");
    for line in ["  a -> b ->\n", "}d -> b ->\n"] {
        assert!(out.contains(line), "no `{line}` in:\n{out}");
    }
}

/// A string's `"` and `\` are escaped in `.brink`, which has no escape for `{`.
#[test]
fn a_string_keeps_its_escaped_characters() {
    let source = |string: &str| format!("VAR v = {string}\n-> s\n=== s ===\n{{v}}\n-> END\n");
    let out = respell_ink_source(&source(r#""a\"b\\c\#d""#)).expect("respells");
    assert!(out.contains(r#""a\"b\\c#d""#), "{out}");
    assert!(respell_ink_source(&source(r#""a\{b""#)).is_err());
}
