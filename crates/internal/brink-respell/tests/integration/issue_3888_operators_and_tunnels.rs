//! Ink's operator levels (issue #3888), from ink to `.brink`, which has others.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use brink_respell::respell_ink_source;

/// The lines the respelled story prints.
fn respelled_lines(ink: &str) -> Vec<String> {
    let brink = respell_ink_source(ink).expect("respells");
    let config = brink_test_harness::ExploreConfig::default();
    let episodes = brink_test_harness::corpus::explore_from_brink_native(&brink, &config);
    assert!(episodes.is_ok(), "{:?}\n{brink}", episodes.as_ref().err());
    let episodes = episodes.expect("just asserted above");
    episodes[0]
        .steps
        .iter()
        .flat_map(|s| s.text.lines())
        .map(|line| line.trim_end().to_owned())
        .collect()
}

/// `.brink` groups these otherwise, so the respell writes parentheses.
#[test]
fn mixed_operators_keep_inks_answers() {
    let ink = "-> s\n=== s ===\n{2 * 7 % 4}\n{2 * 7 / 2}\n{7 / 4 % 3}\n\
               {true or false and false}\n{0 == 1 < 2}\n\
               {10 - 3 + 2}\n-> END\n";
    // inkjs's lines for the ink source.
    assert_eq!(respelled_lines(ink), ["6", "6", "7", "false", "true", "9"]);
}
