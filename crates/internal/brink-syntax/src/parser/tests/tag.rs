use super::check_lossless;

/// Regression test for fuzzer-discovered panic in tag parsing.
/// A block comment before a `#` tag caused `bump_assert(HASH)` to fail
/// because `skip_ws` didn't skip comments while `current()` did.
#[test]
fn fuzz_tag_block_comment_before_hash() {
    let src = "#tag /*comment*/ #tag2\n";
    check_lossless(src);
}

/// #3786: a `\` makes the next character part of the tag, whatever it is.
#[test]
fn an_escaped_character_stays_in_the_tag() {
    use crate::ast::{AstNode, Tag};

    for (line, tag) in [
        (r"x # a \# b", r"a \# b"),
        (r"# a \{b\} \\ c", r"a \{b\} \\ c"),
        (r"{x: y # a \| b \} c}", r"a \| b \} c"),
        (r"* y # a \] \-> c", r"a \] \-> c"),
        // Nothing to escape.
        (r"# a \", r"a \"),
    ] {
        super::check(&format!("{line}\n"));
        let tags: Vec<_> = crate::parse(&format!("{line}\n"))
            .syntax()
            .descendants()
            .filter_map(Tag::cast)
            .map(|tag| tag.text())
            .collect();
        assert_eq!(tags, [tag], "{line}");
    }
}
