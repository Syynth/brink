use crate::SyntaxKind::{
    DIVERT, EOF, GATHER, GATHER_DASHES, HASH, IDENT, L_PAREN, MINUS, NEWLINE, PLUS, R_PAREN, STAR,
    THREAD, TILDE, TUNNEL_ONWARDS,
};

use super::Parser;

/// Parse a gather line.
///
/// ```text
/// gather_line = { gather_dashes ~ label? ~ (choice | mixed_content?) ~ divert? ~ tags? ~ NEWLINE }
/// ```
///
/// When `*` or `+` follows the dashes (and optional label), the gather embeds
/// an inline choice — e.g. `- * hello` is a gather with a choice on the same line.
///
/// Before a logic line, a declaration or a `TODO`, the gather ends without its
/// `NEWLINE`: `- ~ x = 1` is a gather and then a logic line.
pub(crate) fn gather_line(p: &mut Parser<'_, '_>) {
    p.start_node(GATHER);

    // gather_dashes: (WS* ~ "-" ~ !">")+
    gather_dashes(p);
    p.skip_ws();

    // Optional label: (ident)
    if p.current() == L_PAREN && p.nth(1) == IDENT && p.nth(2) == R_PAREN {
        super::choice::label(p);
        p.skip_ws();
    }

    // A statement on the same line (`- ~ x = 1`) is parsed next, as if it
    // stood on a line of its own.
    if p.at(TILDE)
        || super::story::at_author_warning(p, false)
        || super::declaration::at_declaration(p)
    {
        p.finish_node();
        return;
    }

    // So is a header: in ink, `- == foo` starts the knot `foo`.
    if p.reads_as_header() {
        p.start_header();
        p.finish_node();
        return;
    }

    // Inline choice on the same line (e.g. `- * hello`)
    if matches!(p.current(), STAR | PLUS) {
        super::choice::choice(p);
    } else {
        // Optional mixed content
        if !matches!(
            p.current(),
            NEWLINE | EOF | HASH | DIVERT | TUNNEL_ONWARDS | THREAD
        ) {
            super::content::mixed_content(p);
        }

        super::content::trailing_divert_and_tags(p);

        // Trailing newline
        if p.at(NEWLINE) {
            p.bump();
        } else if !p.at(EOF) {
            p.error("expected newline after gather".into());
        }
    }

    p.finish_node();
}

/// Parse gather dashes: one or more `-` (with optional whitespace).
fn gather_dashes(p: &mut Parser<'_, '_>) {
    p.start_node(GATHER_DASHES);
    while p.current() == MINUS {
        p.bump();
        p.skip_ws();
    }
    p.finish_node();
}
