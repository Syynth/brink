//! Tags on choices, and a default choice with nothing after it, from ink to
//! `.brink` (issue #3819).

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use brink_respell::respell_ink_source;
use brink_test_harness::{ExploreConfig, StepOutcome, corpus::explore_from_brink_native};

/// The first episode: each step's text and tags, and the tags on the choices.
fn play(brink: &str) -> Vec<(String, String, Vec<String>)> {
    let episodes = explore_from_brink_native(brink, &ExploreConfig::default());
    assert!(episodes.is_ok(), "{:?}\n{brink}", episodes.as_ref().err());
    let episodes = episodes.expect("just asserted above");
    let first = episodes
        .iter()
        .find(|e| e.choice_path.iter().all(|c| *c == 0));
    let first = first.expect("an episode taking the first choices");
    let mut steps = Vec::new();
    for step in &first.steps {
        let choices = match &step.outcome {
            StepOutcome::Choices { presented, .. } => presented
                .iter()
                .map(|c| format!("{}#{}", c.text, c.tags.join("#")))
                .collect(),
            _ => Vec::new(),
        };
        steps.push((step.text.clone(), step.tags.join(","), choices));
    }
    steps
}

#[test]
fn tags_on_choices_are_kept() {
    let ink = "Hi\n\
               * # a [b # c] d # e\n\
               * # f\n\
               + g[] # h -> END\n\
               - z\n\
               -> END\n";
    let brink = respell_ink_source(ink).expect("respells");
    for line in ["* #a[b #c] d #e\n", "* #f\n", "+ g[] #h -> END\n"] {
        assert!(brink.contains(line), "no `{line}` in:\n{brink}");
    }
    let choices = ["b#a#c", "#f", "g#"].map(str::to_owned).to_vec();
    // inkjs's steps for the ink source.
    assert_eq!(
        play(&brink),
        [
            ("Hi\n".to_owned(), String::new(), choices),
            ("d\n".to_owned(), "a,e".to_owned(), Vec::new()),
            ("z\n".to_owned(), String::new(), Vec::new()),
        ],
        "{brink}"
    );
}

/// `else` needs its braces.
#[test]
fn a_default_choice_with_nothing_after_it_compiles() {
    let brink = respell_ink_source("Hi\n* a\n* ->\n- z\n-> END\n").expect("respells");
    assert!(brink.contains("else {}\n"), "{brink}");
    assert_eq!(play(&brink).len(), 3, "{brink}");
}

/// The space between glue and a tag shows (#3793), so it's written only where
/// ink has one. Before glue it has a spelling after a value too.
#[test]
fn a_space_beside_glue_is_kept() {
    let ink = "VAR n = 1\n{n} <>\na<> # t\nb<># u\nc\n-> END\n";
    let brink = respell_ink_source(ink).expect("respells");
    for line in ["{n} <>\n", "a<> #t\n", "b<>#u\n"] {
        assert!(brink.contains(line), "no `{line}` in:\n{brink}");
    }
    assert_eq!(play(&brink)[0].0, "1 a bc\n", "{brink}");
}

/// The space between a value and a tag shows before glue, so it can't come or
/// go on the way to `.brink`.
#[test]
fn the_space_before_a_tag_is_kept() {
    let ink = "VAR n = 1\n{n} # t\n<>a\n{n}# t\n<>b\nx <> # t\nc\n-> END\n";
    let brink = respell_ink_source(ink).expect("respells");
    for line in ["{n} #t\n", "{n}#t\n"] {
        assert!(brink.contains(line), "no `{line}` in:\n{brink}");
    }
    let lines: Vec<_> = play(&brink).into_iter().map(|(text, ..)| text).collect();
    assert_eq!(lines, ["1 a\n", "1b\n", "x c\n"], "{brink}");
}
