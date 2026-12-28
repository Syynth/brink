use crate::SyntaxKind;
use crate::SyntaxKind::{
    BACKSLASH, BLOCK_COMMENT, DIVERT, EOF, ESCAPE, HASH, L_BRACE, LINE_COMMENT, NEWLINE, PIPE,
    R_BRACE, TAG, TAG_LINE, TAGS, THREAD, TUNNEL_ONWARDS, WHITESPACE,
};

use super::Parser;

/// Parse a tag-only line: `tags divert? NEWLINE`. In a block (`in_block`),
/// the block's `}` can end it too.
///
/// ```text
/// tag_line = { tags ~ divert? ~ NEWLINE }
/// ```
pub(crate) fn tag_line(p: &mut Parser<'_, '_>, in_block: bool) {
    p.start_node(TAG_LINE);
    tags(p, if in_block { &[R_BRACE] } else { &[] });
    super::divert::trailing_divert(p);
    if p.at(NEWLINE) {
        p.bump();
    } else if !p.at_eof() && (!in_block || !p.at(R_BRACE)) {
        p.error("expected newline after tags".into());
    }
    p.finish_node();
}

/// Whether the space here, between a `{…}` and a `#`, shows: a divert comes
/// after the tags, so `{n} # tag -> k` prints `3 there`. Without one the space
/// ends its line and never shows, so it isn't text for translators to see.
pub(crate) fn space_before_tags_is_text(p: &Parser<'_, '_>) -> bool {
    if p.nth_raw(0) != WHITESPACE {
        return false;
    }
    let mut depth = 0_u32;
    let mut i = 1;
    loop {
        match p.nth_raw(i) {
            NEWLINE | EOF | LINE_COMMENT => return false,
            PIPE | R_BRACE if depth == 0 => return false,
            DIVERT | TUNNEL_ONWARDS | THREAD if depth == 0 => return true,
            L_BRACE => depth += 1,
            R_BRACE => depth -= 1,
            BACKSLASH => i += 1,
            _ => {}
        }
        i += 1;
    }
}

/// Parse one or more tags: `#text #text ...`. `stops` are the tokens that
/// also end a tag where it is.
///
/// ```text
/// tags = { tag+ }
/// tag  = { "#" ~ (inline_logic | escape | TAG_CHAR)* }
/// TAG_CHAR = { !(NEWLINE | "#" | "->" | "->->" | "<-" | stop) ~ ANY }
/// ```
pub(crate) fn tags(p: &mut Parser<'_, '_>, stops: &[SyntaxKind]) {
    p.start_node(TAGS);

    while p.current() == HASH {
        tag(p, stops);
    }
    // A `//` comment after them.
    p.skip_ws();

    p.finish_node();
}

/// Parse a single tag. As in ink, a divert ends it, `{...}` is a value in it
/// and comments aren't part of it.
///
/// A directive (`#@was(...)`) isn't a tag to ink. It runs to the end of the
/// line, because the editor's fixes remove such a line whole.
fn tag(p: &mut Parser<'_, '_>, stops: &[SyntaxKind]) {
    p.start_node(TAG);
    p.skip_ws();
    let directive = p.nth_text(1).starts_with('@');
    p.bump_assert(HASH); // the `#`

    loop {
        match p.nth_raw(0) {
            HASH | NEWLINE | EOF | LINE_COMMENT => break,
            DIVERT | TUNNEL_ONWARDS | THREAD if !directive => break,
            stop if stops.contains(&stop) => break,
            BLOCK_COMMENT => p.bump(),
            BACKSLASH => escape(p),
            L_BRACE => super::inline::inline_logic(p),
            _ => p.bump_text(),
        }
    }

    p.finish_node();
}

/// Parse a `\` in a tag: the character after it is part of the tag, whatever
/// it is. At the end of a line it's just a `\`.
fn escape(p: &mut Parser<'_, '_>) {
    if matches!(p.nth_raw(1), NEWLINE | EOF) {
        p.bump();
        return;
    }
    p.start_node(ESCAPE);
    p.bump(); // backslash
    p.bump_text(); // escaped char
    p.finish_node();
}
