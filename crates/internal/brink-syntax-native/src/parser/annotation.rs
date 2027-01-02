//! `@[name(args)]` — the annotation-line channel, paren-clause grammar
//! (charter §11 / NS-A2 lineage, `docs/directive-annotations-spec.md`
//! §5b's `@[effects(pure, silent, reads(gold, hp))]`).

use crate::SyntaxKind::{
    ANNOTATION_ARG, ANNOTATION_ARGS, ANNOTATION_LINE, AT_L_BRACKET, COLON_COLON, COMMA, EQ, FLOAT,
    FLOAT_LIT, IDENT, INTEGER, INTEGER_LIT, L_BRACKET, L_PAREN, NEWLINE, QUOTE, R_BRACKET, R_PAREN,
    STRING_ESCAPE, STRING_LIT, STRING_TEXT,
};

use super::Parser;

pub(crate) fn annotation_line(p: &mut Parser<'_, '_>) {
    p.start_node(ANNOTATION_LINE);
    let open = p.open(AT_L_BRACKET);
    p.expect(IDENT);
    if p.at(L_PAREN) {
        annotation_args(p);
    }
    p.close(R_BRACKET, open);
    // Anything else on the line is unexpected — consume to newline so the
    // parser stays line-synchronized (mirrors `brink-syntax`'s
    // `annotation_line` recovery).
    let mut trailing = false;
    while !p.at_eof() && p.nth_raw(0) != NEWLINE {
        if !matches!(p.nth_raw(0), crate::SyntaxKind::WHITESPACE) {
            trailing = true;
        }
        p.bump();
    }
    if trailing {
        p.error("unexpected text after `]` on an annotation line".into());
    }
    if p.at(NEWLINE) {
        p.bump();
    }
    p.finish_node();
}

fn annotation_args(p: &mut Parser<'_, '_>) {
    p.start_node(ANNOTATION_ARGS);
    let open = p.open(L_PAREN);
    if p.enter_depth() {
        p.skip_ws_and_newlines();
        while p.peek_skip_nl() != R_PAREN && !p.at_eof() {
            let before = p.pos();
            annotation_arg(p);
            if p.pos() == before {
                p.error_recover("unexpected token in annotation arguments");
                p.skip_ws_and_newlines();
                continue;
            }
            p.skip_ws_and_newlines();
            if !p.eat(COMMA) {
                break;
            }
            p.skip_ws_and_newlines();
        }
        p.exit_depth();
    }
    p.close(R_PAREN, open);
    p.finish_node();
}

/// One argument: a bare `IDENT`, `IDENT(ANNOTATION_ARGS)` (the nested
/// paren-clause form), `IDENT = STRING` (the key/value clause form —
/// issue #1719, `@[element(args = "…")]` / `@[style(chan = "…")]`), an
/// unquoted `::`-separated module `PATH`
/// (`story::old::path` — issue #1349, companion to the closed #1286's
/// `@[was(...)]` native rename migration; reuses `expr::path`'s
/// `PATH`/`PATH_SEGMENT` production verbatim rather than inventing a
/// second one, so `Path::segments`/`Path::crosses_module_wall` work the
/// same here as everywhere else `PATH` appears), or a literal
/// (`INTEGER`/`FLOAT`/`STRING` — the future `@[maxlen(80)]`-shaped tenants
/// `directive-annotations-spec.md` §6 names).
fn annotation_arg(p: &mut Parser<'_, '_>) {
    match p.current() {
        // A second non-trivia token of `::` commits to the path
        // production instead of a bare ident — `nth(1)` skips trivia, so
        // `story ::old` (unlikely but not forbidden) still resolves to a
        // path rather than leaving a dangling `::old` for the caller's
        // comma/`)` loop to choke on.
        IDENT if p.nth(1) == COLON_COLON => {
            p.start_node(ANNOTATION_ARG);
            super::expr::path(p);
            p.finish_node();
        }
        IDENT => {
            p.start_node(ANNOTATION_ARG);
            p.expect(IDENT);
            if p.at(L_PAREN) {
                annotation_args(p);
            } else if p.at(EQ) {
                // The key/value clause form (issue #1719): `key = "value"`,
                // widened by issue #2164 to also accept `key = <integer>`
                // (`@[convention(…, order = 30)]`) — the ordering key is a
                // bare integer, RULED (`docs/decision-log.md` 2026-08-03),
                // not a quoted string like every other clause value this
                // grammar has carried until now — and widened again by
                // issue #2178 to also accept `key = <ident>`
                // (`@[convention(…, attach = Cue)]`) — the attached
                // schema is a declared `struct` *name*, so this is a bare
                // identifier, not a string or integer literal either. A
                // malformed right-hand side is NOT recovered: it leaves
                // no `STRING_LIT`/`INTEGER_LIT`/`IDENT` child for
                // `AnnotationArg::eq_value`/`eq_int_value`/
                // `eq_ident_value` to find (the lowering-side reader
                // diagnoses that as a missing value), but the token itself
                // is left unconsumed, which desyncs the enclosing
                // `annotation_args`/`annotation_line` loops — expect a real
                // parser error (`expected R_PAREN`, then `expected
                // R_BRACKET`, then a trailing-text error on the line) for
                // neither shape, not a single clean diagnostic.
                p.expect(EQ);
                if p.at(QUOTE) {
                    annotation_string_value(p);
                } else if p.at(INTEGER) {
                    annotation_integer_value(p);
                } else if p.at(IDENT) {
                    // `eat`, not a raw `bump` — `bump` would consume
                    // whatever raw token sits at `self.pos` next, which is
                    // the trailing whitespace `p.expect(EQ)` didn't flush
                    // (only leading trivia is flushed on `eat`/`expect`),
                    // not the `IDENT` itself. This is exactly the bug
                    // class `eat`'s own doc warns about ("annotation_arg
                    // bumping a stray space instead of the next IDENT").
                    // Bumped as a bare sibling token (no wrapping node),
                    // exactly like the top-level bare-`IDENT` arm above —
                    // `AnnotationArg::eq_ident_value` finds it as the
                    // *second* direct-child `IDENT` token (the key is the
                    // first).
                    p.eat(IDENT);
                }
            }
            p.finish_node();
        }
        INTEGER => {
            p.start_node(ANNOTATION_ARG);
            p.start_node(INTEGER_LIT);
            p.expect(INTEGER);
            p.finish_node();
            p.finish_node();
        }
        FLOAT => {
            p.start_node(ANNOTATION_ARG);
            p.start_node(FLOAT_LIT);
            p.expect(FLOAT);
            p.finish_node();
            p.finish_node();
        }
        QUOTE => {
            p.start_node(ANNOTATION_ARG);
            super::expr::string_lit(p);
            p.finish_node();
        }
        _ => {}
    }
}

/// A `STRING_LIT` for an annotation clause's `= "value"` right-hand side
/// (issue #1719) — deliberately **not** `expr::string_lit`.
///
/// String-mode lexing (`lexer::lex_string_token`) always emits `[`/`]` as
/// their own `L_BRACKET`/`R_BRACKET` tokens rather than folding them into
/// `STRING_TEXT`, so choice-bracket boundaries (charter §5's `[]`
/// display-split) stay visible inside dialogue-quoted content. `expr::
/// string_lit`'s loop only accepts `STRING_TEXT`/`STRING_ESCAPE`/`{expr}`
/// interpolation, so it breaks out the instant it meets one of those
/// bracket tokens — fatal for a regex pattern with a character class
/// (`@[element(args = "^(?<chan>[A-Z0-9-]+): (?<text>.+)$")]`, the spec's
/// own §3.5b fixture). An annotation clause value is never dialogue
/// choice-text, so this variant folds `L_BRACKET`/`R_BRACKET` back in as
/// literal content instead of breaking on them — the one behavioral
/// difference from `expr::string_lit`. It still builds a `STRING_LIT`
/// node (same `SyntaxKind`), so `AnnotationArg::eq_value`'s
/// `support::child::<StringLit>` cast and every other `STRING_LIT`
/// consumer keep working unchanged.
///
/// `{…}` interpolation is deliberately **not** accepted here (unlike
/// `expr::string_lit`): an annotation value is never dialogue text, so
/// there is no locale-resolution reason to parse an interpolation node —
/// and the lowering-side reader (`brink_frontend_native::annotation::
/// eq_value_text`) only folds tokens, not nodes, so a `{…}` silently
/// vanished from the value (and from a regex pattern, silently truncated
/// it) when this was accepted. Hitting `{` here just ends the loop, the
/// same as any other unrecognized token, and `p.expect(QUOTE)` below
/// reports the resulting mismatch.
fn annotation_string_value(p: &mut Parser<'_, '_>) {
    p.start_node(STRING_LIT);
    p.expect(QUOTE);
    while matches!(
        p.current(),
        STRING_TEXT | STRING_ESCAPE | L_BRACKET | R_BRACKET
    ) {
        p.bump();
    }
    p.expect(QUOTE);
    p.finish_node();
}

/// An `INTEGER_LIT` for an annotation clause's `= <integer>` right-hand
/// side (issue #2164, `@[convention(…, order = 30)]`) — a plain sibling
/// wrap of the single `INTEGER` token, the same shape [`annotation_arg`]'s
/// own top-level `INTEGER` arm already builds for a bare numeric argument.
/// A key/value clause reuses that shape rather than inventing a second
/// integer-literal node kind: `AnnotationArg::eq_int_value`'s
/// `support::child::<IntegerLit>` cast works identically for either.
fn annotation_integer_value(p: &mut Parser<'_, '_>) {
    p.start_node(INTEGER_LIT);
    p.expect(INTEGER);
    p.finish_node();
}
