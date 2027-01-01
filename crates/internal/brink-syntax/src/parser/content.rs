use crate::SyntaxKind::{
    BACKSLASH, BLOCK_COMMENT, CONTENT_LINE, DIVERT, EOF, ESCAPE, GLUE, GLUE_NODE, HASH, L_BRACE,
    LINE_COMMENT, MIXED_CONTENT, NEWLINE, PIPE, R_BRACE, TEXT, THREAD, TUNNEL_ONWARDS, WHITESPACE,
};

use super::Parser;

/// Parse a content line: mixed content and/or divert, optional tags, then newline.
///
/// ```text
/// content_line = { mixed_content ~ (divert ~ tags? | tags ~ divert?)? ~ NEWLINE }
/// ```
///
/// A content line may start with mixed content, a divert, or both (text then divert).
pub(crate) fn content_line(p: &mut Parser<'_, '_>) {
    p.start_node(CONTENT_LINE);

    if !super::divert::at_divert(p) {
        mixed_content(p);
    }
    trailing_divert_and_tags(p);
    if p.at(NEWLINE) {
        p.bump();
    } else if !p.at(EOF) {
        p.error("expected newline at end of content line".into());
    }
    p.finish_node();
}

/// Parse the end of a line of content: a divert, tags, or both. ink has the
/// tags first; brink takes either order.
pub(crate) fn trailing_divert_and_tags(p: &mut Parser<'_, '_>) {
    let diverts = super::divert::at_divert(p);
    super::divert::trailing_divert(p);
    if p.current() == HASH {
        super::tag::tags(p, &[]);
        if !diverts {
            super::divert::trailing_divert(p);
        }
    }
}

/// Parse mixed content: a sequence of content elements (text, glue, inline
/// logic, escapes).
///
/// ```text
/// mixed_content = { content_element+ }
/// content_element = { inline_logic | glue | content_escape | text_content }
/// ```
pub(crate) fn mixed_content(p: &mut Parser<'_, '_>) {
    p.start_node(MIXED_CONTENT);

    loop {
        if matches!(p.current(), DIVERT | TUNNEL_ONWARDS | THREAD | HASH) {
            p.skip_comments_before_space();
        }
        match p.current() {
            // A space between a `{…}` and a divert is text: ink prints
            // `3 there` for `{n} -> k`. After text it is already taken.
            DIVERT | TUNNEL_ONWARDS | THREAD if p.nth_raw(0) == WHITESPACE => text_content(p),

            // Stop characters for mixed content
            HASH if super::tag::space_before_tags_is_text(p) => text_content(p),

            NEWLINE | EOF | HASH | DIVERT | TUNNEL_ONWARDS | THREAD => break,

            // Glue `<>`
            GLUE => {
                p.skip_ws(); // flush trivia before the GLUE token
                p.start_node(GLUE_NODE);
                p.bump();
                p.finish_node();
            }

            // Content escape: `\` followed by non-newline. A space before it
            // is text, which the catch-all arm takes first.
            BACKSLASH if p.nth_raw(0) == BACKSLASH && !matches!(p.nth_raw(1), NEWLINE | EOF) => {
                p.start_node(ESCAPE);
                p.bump(); // backslash
                p.bump_text(); // escaped char
                p.finish_node();
            }

            // Inline logic `{ ... }` -- dispatch to inline parser
            L_BRACE => {
                // If there's trivia (whitespace) between the previous
                // element and this `{`, emit it as text first so it
                // doesn't get silently dropped.  `text_content` handles
                // WHITESPACE tokens but stops on BLOCK_COMMENT /
                // LINE_COMMENT, so also skip those to avoid stalling.
                if p.nth_raw(0) == L_BRACE {
                    super::inline::inline_logic(p);
                } else {
                    let before = p.pos();
                    text_content(p);
                    // If text_content made no progress, the raw position
                    // sits on a mid-line comment (the only trivia
                    // `text_content` treats as a stop token -- see
                    // `skip_comment_tokens`'s doc comment). Elide just the
                    // comment token(s) and retry; any whitespace on either
                    // side is real content and stays for `text_content` to
                    // fold into the surrounding TEXT run on the next pass.
                    if p.pos() == before {
                        p.skip_comment_tokens();
                    }
                }
            }

            // Everything else is text content
            _ => {
                let before = p.pos();
                text_content(p);
                if p.pos() == before {
                    // Zero progress has two possible causes here:
                    //
                    //  1. The raw position sits on a mid-line comment
                    //     (`BLOCK_COMMENT`/`LINE_COMMENT`) -- the only
                    //     trivia kind `text_content` stops on. Eliding it
                    //     (comment tokens only, not surrounding
                    //     whitespace -- see `skip_comment_tokens`) always
                    //     advances `p.pos()`, so retry via the outer loop
                    //     on the next iteration.
                    //  2. The raw position sits on a genuine non-trivia
                    //     stop token with no other arm to claim it (a
                    //     stray `}`, a stray `|`, or a `\` immediately
                    //     before newline/EOF). `skip_comment_tokens` is a
                    //     no-op here, so the position truly cannot move
                    //     and we must break to avoid looping forever.
                    p.skip_comment_tokens();
                    if p.pos() == before {
                        break;
                    }
                }
            }
        }
    }

    p.finish_node();
}

/// Parse a run of text tokens into a `TEXT` node.
///
/// The lexer emits fine-grained tokens for text (IDENT, WHITESPACE, DOT, etc.).
/// The parser collects runs of non-structural tokens until hitting a stop
/// character for the current text context.
///
/// Stop characters for `text_content` (from pest `TEXT_CHAR`):
/// NEWLINE, `{`, `}`, `<>`, `->`, `->->`, `<-`, `//`, `/*`, `#`, `|`, `\`
fn text_content(p: &mut Parser<'_, '_>) {
    p.start_node(TEXT);

    loop {
        if p.at_eof() {
            break;
        }
        match p.nth_raw(0) {
            // Stop characters
            NEWLINE | L_BRACE | R_BRACE | GLUE | DIVERT | TUNNEL_ONWARDS | THREAD
            | LINE_COMMENT | BLOCK_COMMENT | HASH | PIPE | BACKSLASH | EOF => break,
            // Everything else is text
            _ => p.bump_text(),
        }
    }

    p.finish_node();
}
