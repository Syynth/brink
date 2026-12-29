//! A list item's own value, from ink to `.brink` (issue #3827).

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use brink_respell::respell_ink_source;
use brink_test_harness::{ExploreConfig, corpus::explore_from_brink_native};

#[test]
fn list_item_values_are_kept() {
    let ink = "LIST Mood = Awful = -2, Bad, (Fine) = 7, (Great = 9)\n\
               LIST_VALUE: {LIST_VALUE(Awful)} {LIST_VALUE(Bad)} {LIST_VALUE(Fine)}, {Mood}\n\
               -> END\n";
    let brink = respell_ink_source(ink).expect("respells");
    let line = "flags Mood = Awful = -2, Bad, (Fine = 7), (Great = 9)\n";
    assert!(brink.contains(line), "no `{line}` in:\n{brink}");
    let episodes = explore_from_brink_native(&brink, &ExploreConfig::default());
    assert!(episodes.is_ok(), "{:?}\n{brink}", episodes.as_ref().err());
    let episodes = episodes.expect("just asserted above");
    let text: String = episodes[0].steps.iter().map(|s| s.text.as_str()).collect();
    // inkjs's text for the ink source.
    assert_eq!(text, "LIST_VALUE: -2 -1 7, Fine, Great\n", "{brink}");
}
