use crate::SyntaxKind::{
    BACKSLASH, BLOCK_COMMENT, CHOICE, CHOICE_BRACKET_CONTENT, CHOICE_BULLETS, CHOICE_CONDITION,
    CHOICE_INNER_CONTENT, CHOICE_START_CONTENT, DIVERT, EOF, ESCAPE, GLUE, GLUE_NODE, HASH, IDENT,
    IDENTIFIER, L_BRACE, L_BRACKET, L_PAREN, LABEL, LINE_COMMENT, MINUS, NEWLINE, PIPE, PLUS,
    R_BRACE, R_BRACKET, R_PAREN, STAR, TAG, TAGS, TEXT, THREAD, TUNNEL_ONWARDS, WHITESPACE,
};

use super::Parser;

/// Parse a choice line.
///
/// ```text
/// choice = {
///     choice_bullets
///   ~ label?
///   ~ (NEWLINE ~ &(!NEWLINE ~ ANY))?
///   ~ choice_condition*
///   ~ choice_start_content?
///   ~ choice_bracket_content?
///   ~ choice_inner_content?
///   ~ divert?
///   ~ tags?
///   ~ NEWLINE
/// }
/// ```
pub(crate) fn choice(p: &mut Parser<'_, '_>) {
    p.start_node(CHOICE);

    // choice_bullets: (WS* ~ ("*" | "+"))+
    choice_bullets(p);
    p.skip_ws();

    // Optional label: (ident)
    if p.current() == L_PAREN && p.nth(1) == IDENT && p.nth(2) == R_PAREN {
        label(p);
        p.skip_ws();

        // Optional newline after label (if next line has content)
        if p.current() == NEWLINE && !matches!(p.nth(1), NEWLINE | EOF) {
            p.bump(); // NEWLINE
        }
    }

    // Optional conditions: { expr }*
    while p.current() == L_BRACE {
        choice_condition(p);
        p.skip_ws();
    }

    // Handle continuation lines: when the choice line has only conditions
    // and no text, continuation lines can provide additional conditions
    // and/or the choice text (start content). In ink:
    //   * { true } { true }
    //     { true and true }  one
    // The conditions from all lines are ANDed together and "one" is the
    // choice display text.
    while p.current() == NEWLINE && !matches!(p.nth(1), NEWLINE | EOF | STAR | PLUS | MINUS) {
        p.bump(); // consume NEWLINE
        p.skip_ws();
        while p.current() == L_BRACE {
            choice_condition(p);
            p.skip_ws();
        }
        // Text or bracket content follows — exit loop, existing code handles it
        if at_choice_content(p) || p.current() == L_BRACKET {
            break;
        }
    }

    // choice_start_content: content elements before [
    if at_choice_content(p) && p.current() != L_BRACKET {
        choice_start_content(p);
    }

    // Tags after start content (before bracket region)
    if p.current() == HASH {
        choice_tags(p);
    }

    // choice_bracket_content: [ content ]
    if p.current() == L_BRACKET {
        choice_bracket_content(p);
    }

    // choice_inner_content: content elements after ]
    // Also check raw token — inklecate preserves whitespace between ] and ->
    // as inner content text, but current() skips it as trivia.
    if at_choice_content(p) || p.nth_raw(0) == WHITESPACE {
        choice_inner_content(p);
    }

    // Tags after inner content (before divert)
    if p.current() == HASH {
        choice_tags(p);
    }

    // Optional trailing divert
    p.skip_ws();
    if super::divert::at_divert(p) {
        super::divert::divert(p);
    }

    // Optional trailing tags (after divert)
    if p.current() == HASH {
        choice_tags(p);
    }

    // Trailing newline
    if p.at(NEWLINE) {
        p.bump();
    } else if !p.at_eof() {
        p.error("expected newline after choice".into());
    }

    p.finish_node();
}

/// Parse choice bullets: one or more `*` or `+` (with optional whitespace).
fn choice_bullets(p: &mut Parser<'_, '_>) {
    p.start_node(CHOICE_BULLETS);
    while matches!(p.current(), STAR | PLUS) {
        p.bump();
        p.skip_ws();
    }
    p.finish_node();
}

/// Parse a label: `( ident )`.
/// Used by both choices and gathers.
pub(crate) fn label(p: &mut Parser<'_, '_>) {
    p.start_node(LABEL);
    p.bump(); // L_PAREN
    p.skip_ws();
    p.start_node(IDENTIFIER);
    p.expect(IDENT);
    p.finish_node();
    p.skip_ws();
    p.expect(R_PAREN);
    p.finish_node();
}

/// Parse choice condition: `{ expr }`.
fn choice_condition(p: &mut Parser<'_, '_>) {
    p.start_node(CHOICE_CONDITION);
    p.bump(); // L_BRACE
    p.skip_ws();
    super::expression::expression(p);
    p.skip_ws();
    p.expect(R_BRACE);
    p.finish_node();
}

/// Parse content before the bracket.
fn choice_start_content(p: &mut Parser<'_, '_>) {
    p.start_node(CHOICE_START_CONTENT);
    choice_content_elements(p);
    p.finish_node();
}

/// Parse bracketed content: `[ content ]`.
fn choice_bracket_content(p: &mut Parser<'_, '_>) {
    p.start_node(CHOICE_BRACKET_CONTENT);
    p.bump(); // L_BRACKET
    // Use nth_raw(0) for termination so that whitespace before `]` is
    // consumed as content text (via `choice_text`) rather than skipped as
    // trivia.  `p.current()` skips WHITESPACE, which would cause the loop
    // to exit early and leave the raw position at the whitespace token
    // instead of at R_BRACKET.
    while p.nth_raw(0) != R_BRACKET && !matches!(p.nth_raw(0), NEWLINE | EOF) {
        // Parse tags within bracket content
        if p.current() == HASH {
            choice_tags(p);
            continue;
        }
        let before = p.pos();
        choice_content_element(p);
        if p.pos() == before {
            // No progress — consume the stuck token to avoid infinite loop
            p.bump();
        }
    }
    if p.nth_raw(0) == R_BRACKET {
        p.bump();
    } else {
        p.error("expected `]`".into());
    }
    p.finish_node();
}

/// Parse content after the bracket.
fn choice_inner_content(p: &mut Parser<'_, '_>) {
    p.start_node(CHOICE_INNER_CONTENT);
    choice_content_elements(p);
    p.finish_node();
}

/// Parse choice content elements until a stop character.
fn choice_content_elements(p: &mut Parser<'_, '_>) {
    while (at_choice_content(p) || p.nth_raw(0) == WHITESPACE) && p.nth_raw(0) != L_BRACKET {
        let before = p.pos();
        choice_content_element(p);
        // Zero progress has two possible causes here (mirrors
        // `content::mixed_content`'s catch-all arm, #2366/#2958):
        //
        //  1. The raw position sits on a mid-line comment
        //     (`BLOCK_COMMENT`/`LINE_COMMENT`) -- the only trivia kind
        //     `choice_text` treats as a stop token. Eliding it (comment
        //     tokens only, not surrounding whitespace -- see
        //     `skip_comment_tokens`) always advances `p.pos()`, so retry
        //     via the outer loop on the next iteration.
        //  2. The raw position sits on a genuine non-trivia stop token
        //     with no arm to claim it (e.g. `]` accepted by
        //     `at_choice_content` but not consumed by
        //     `choice_content_element`). `skip_comment_tokens` is a no-op
        //     here, so the position truly cannot move and we must break
        //     to avoid looping forever.
        if p.pos() == before {
            p.skip_comment_tokens();
            if p.pos() == before {
                break;
            }
        }
    }
}

/// Parse a single choice content element.
fn choice_content_element(p: &mut Parser<'_, '_>) {
    // Consume leading whitespace as text so it isn't silently dropped
    // as trivia by a subsequent inline_logic / skip_ws call.
    if p.nth_raw(0) == WHITESPACE {
        choice_text(p);
        return;
    }
    match p.current() {
        L_BRACE => {
            // If there's trivia (a mid-line comment, possibly with
            // adjacent whitespace) between the previous element and this
            // `{`, emit it as text first so it isn't silently dropped by
            // `inline_logic`'s own trivia handling -- mirrors
            // `content::mixed_content`'s identically-guarded `L_BRACE` arm
            // (#2366/#2958). `choice_text` stops on `BLOCK_COMMENT`/
            // `LINE_COMMENT`, so it may make zero progress here; the outer
            // `choice_content_elements` loop's `skip_comment_tokens` retry
            // picks up from there.
            if p.nth_raw(0) == L_BRACE {
                super::inline::inline_logic(p);
            } else {
                choice_text(p);
            }
        }
        GLUE => {
            p.skip_ws();
            p.start_node(GLUE_NODE);
            p.bump();
            p.finish_node();
        }
        BACKSLASH if p.nth_raw(0) == BACKSLASH && !matches!(p.nth(1), NEWLINE | EOF) => {
            p.start_node(ESCAPE);
            p.bump(); // backslash
            p.bump_text(); // escaped char
            p.finish_node();
        }
        _ => {
            choice_text(p);
        }
    }
}

/// Parse a run of choice text characters.
fn choice_text(p: &mut Parser<'_, '_>) {
    p.start_node(TEXT);
    loop {
        if p.at_eof() {
            break;
        }
        match p.nth_raw(0) {
            NEWLINE | L_BRACKET | R_BRACKET | L_BRACE | R_BRACE | GLUE | DIVERT
            | TUNNEL_ONWARDS | LINE_COMMENT | BLOCK_COMMENT | HASH | BACKSLASH | EOF | THREAD => {
                break;
            }
            _ => p.bump_text(),
        }
    }
    p.finish_node();
}

/// Returns `true` if we're at a choice content character.
///
/// `MINUS` is allowed here: all call sites are already past the choice bullets
/// (same line as the `*`/`+`) or inside the continuation loop, which guards
/// against a following-line gather via `p.nth(1) != MINUS`. A same-line `-`
/// is text content like `-- em dash --`; a line-leading `-` is still treated
/// as a gather by the outer weave parser.
fn at_choice_content(p: &Parser<'_, '_>) -> bool {
    !matches!(
        p.current(),
        NEWLINE | EOF | HASH | DIVERT | TUNNEL_ONWARDS | THREAD | PIPE | R_BRACE
    )
}

/// Parse one or more tags within a choice line.
///
/// Unlike `super::tag::tags`, these tags stop at choice-significant tokens
/// (`[`, `]`, `->`) so they don't consume bracket regions or diverts.
fn choice_tags(p: &mut Parser<'_, '_>) {
    p.start_node(TAGS);
    while p.current() == HASH {
        choice_tag(p);
    }
    p.finish_node();
}

/// Parse a single tag within a choice line.
fn choice_tag(p: &mut Parser<'_, '_>) {
    p.start_node(TAG);
    p.skip_ws();
    p.bump_assert(HASH);
    loop {
        if p.at_eof() {
            break;
        }
        match p.nth_raw(0) {
            HASH | NEWLINE | EOF | L_BRACKET | R_BRACKET | DIVERT | TUNNEL_ONWARDS => break,
            BACKSLASH => super::tag::escape(p),
            L_BRACE => {
                // Dynamic tag content: evaluate inline expressions
                super::inline::inline_logic(p);
            }
            _ => p.bump_text(),
        }
    }
    p.finish_node();
}
