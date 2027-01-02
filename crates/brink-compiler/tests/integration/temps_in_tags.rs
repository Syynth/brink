//! A `~ temp` in a block inside a tag (#3745). It had no place, so reading it
//! was an error. ink plays these, but its tag holds the block's line breaks
//! differently, so they can't be in `tests/tier4-generated` like the ones for
//! a choice's text and a string.

use super::visit_counts::play;

#[test]
fn a_temp_in_a_tag_can_be_read_after_it() {
    for (line, expected) in [
        ("Hi # a {x:\n  ~ temp z = 4\n  q {z}\n}", "Hi\n4\n"),
        ("* [p # a {x:\n  ~ temp z = 4\n  q {z}\n}]\n-", "4\n"),
    ] {
        let source = format!("VAR x = true\n{line}\n{{z}}\n-> END\n");
        assert_eq!(play("story.ink", &source), expected, "{line}");
    }
}
