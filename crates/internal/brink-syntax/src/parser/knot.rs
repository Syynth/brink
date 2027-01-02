use crate::SyntaxKind::{
    COMMA, DIVERT, EOF, EQ, EQ_EQ, IDENTIFIER, KNOT_BODY, KNOT_DEF, KNOT_HEADER, KNOT_PARAM_DECL,
    KNOT_PARAMS, KW_FUNCTION, KW_REF, L_PAREN, NEWLINE, R_PAREN, STITCH_BODY, STITCH_DEF,
    STITCH_HEADER,
};

use super::Parser;
use super::types::{at_type_annotation, type_annotation};

/// Returns `true` if we're at a knot header (`== ...`).
pub(crate) fn at_knot(p: &Parser<'_, '_>) -> bool {
    p.current() == EQ_EQ && p.at_header()
}

/// Returns `true` if we're at a stitch header (`= ...` but not `==` or `=>`).
///
/// What follows the `=` is looked at in `Parser::find_headers`, which skips
/// trivia.
pub(crate) fn at_stitch(p: &Parser<'_, '_>) -> bool {
    p.current() == EQ && p.at_header()
}

/// Parse a knot definition.
///
/// ```text
/// knot_definition = { knot_header ~ NEWLINE ~ knot_body }
/// ```
pub(crate) fn knot_definition(p: &mut Parser<'_, '_>) {
    p.start_node(KNOT_DEF);
    header_line(p, knot_header);
    knot_body(p);
    p.finish_node();
}

/// Parse a header and the end of its line. Only a comment can come between
/// them (#3982).
fn header_line(p: &mut Parser<'_, '_>, header: fn(&mut Parser<'_, '_>)) {
    let errors = p.errors.len();
    header(p);
    p.skip_ws();
    if p.at(NEWLINE) {
        p.bump();
    } else if !p.at(EOF) && p.errors.len() == errors {
        p.error("text can't follow the name of a knot or stitch on the same line".into());
    }
}

/// Parse a knot header.
///
/// ```text
/// knot_header = { "==" ~ "="* ~ INLINE_WS* ~ ("function" ~ INLINE_WS*)? ~ identifier
///                 ~ INLINE_WS* ~ knot_params? ~ INLINE_WS* ~ ("==" ~ "="*)? }
/// ```
///
/// Whitespace after `function` is **optional** (`INLINE_WS*`, not `+`) —
/// the same notation-vs-code gap #2695 fixed for `stitch_header` below,
/// found as a sibling still present in this very function while sweeping
/// for #2707: the body is `p.bump()` then `p.skip_ws()` (zero or more).
/// The zero-whitespace form is lexically unreachable, though, for the same
/// reason `VAR`/`CONST`/`LIST`/`EXTERNAL` are in `declaration.rs`:
/// `function` and the knot name that follows are both scanned by the same
/// identifier-character loop, so `functionGreet` lexes as one `IDENT`
/// token, never `KW_FUNCTION` + `IDENT` — pinned by
/// `function_keyword_no_whitespace_fuses` in `tests/knot/cst.rs`.
fn knot_header(p: &mut Parser<'_, '_>) {
    p.start_node(KNOT_HEADER);
    // Opening equals: `==` followed by optional extra `=` or `==` tokens
    p.bump(); // first EQ_EQ
    eat_extra_equals(p);
    p.skip_ws();

    // Optional `function` keyword
    if p.current() == KW_FUNCTION {
        p.bump();
        p.skip_ws();
    }

    // Knot name
    p.start_node(IDENTIFIER);
    p.expect_ident_or_keyword();
    p.finish_node();
    p.skip_ws();

    // Optional params
    if p.current() == L_PAREN {
        knot_params(p);
        p.skip_ws();
    }

    // Optional return type annotation (TM-2, docs/typed-mode-spec.md §3):
    // `): type ===` in function-header return position.
    if at_type_annotation(p) {
        type_annotation(p);
        p.skip_ws();
    }

    // Optional trailing equals
    if p.current() == EQ_EQ || p.current() == EQ {
        eat_extra_equals(p);
    }

    p.finish_node();
}

/// Parse knot parameters: `( param, param, ... )`
///
/// ```text
/// knot_params = { "(" ~ knot_param_decl_list? ~ ")" }
/// knot_param_decl = { ("ref" ~)? ~ identifier }
/// ```
fn knot_params(p: &mut Parser<'_, '_>) {
    p.start_node(KNOT_PARAMS);
    p.bump(); // L_PAREN
    p.skip_ws();

    if p.current() != R_PAREN {
        knot_param_decl(p);
        loop {
            p.skip_ws();
            if !p.eat(COMMA) {
                break;
            }
            p.skip_ws();
            knot_param_decl(p);
        }
    }

    p.skip_ws();
    p.expect(R_PAREN);
    p.finish_node();
}

fn knot_param_decl(p: &mut Parser<'_, '_>) {
    p.start_node(KNOT_PARAM_DECL);
    // `->` before a param declares a divert-type parameter (the caller passes
    // a divert target rather than a value).  C# ref: `FlowDecl` in
    // `InkParser_Knots.cs`.
    if p.current() == DIVERT {
        p.bump();
        p.skip_ws();
    }
    if p.keyword() == KW_REF {
        p.bump_keyword();
        p.skip_ws();
    }
    p.start_node(IDENTIFIER);
    p.expect_ident_or_keyword();
    p.finish_node();
    // Optional param type annotation (TM-2, docs/typed-mode-spec.md §3):
    // `name: type`. `at_type_annotation` only peeks (non-destructive), so
    // the non-annotated case consumes nothing extra here — unchanged CST
    // for every pre-existing (unannotated) param.
    if at_type_annotation(p) {
        type_annotation(p);
    }
    p.finish_node();
}

/// Parse the body of a knot (lines + stitches until the next knot or EOF).
///
/// Declarations are parsed inline (ink allows them wherever a statement can
/// stand). Only `IMPORT` terminates the body.
fn knot_body(p: &mut Parser<'_, '_>) {
    p.start_node(KNOT_BODY);
    loop {
        p.skip_ws();
        if p.at_eof() || at_knot(p) {
            break;
        }
        // `IMPORT` terminates the body (but not the other declarations)
        if super::declaration::at_declaration(p) && !super::declaration::at_inline_declaration(p) {
            break;
        }
        let before = p.pos();
        if at_stitch(p) {
            stitch_definition(p);
        } else if super::declaration::at_inline_declaration(p) {
            p.up_to_header(|p| super::declaration::declaration(p, false));
        } else {
            p.up_to_header(super::story::line);
        }
        if p.pos() == before {
            p.error_recover("unexpected token in knot body");
        }
    }
    p.finish_node();
}

/// Parse a stitch definition.
///
/// ```text
/// stitch_definition = { stitch_header ~ NEWLINE ~ stitch_body }
/// ```
pub(crate) fn stitch_definition(p: &mut Parser<'_, '_>) {
    p.start_node(STITCH_DEF);
    header_line(p, stitch_header);
    stitch_body(p);
    p.finish_node();
}

/// Parse a stitch header.
///
/// ```text
/// stitch_header = { "=" ~ !("=" | ">") ~ INLINE_WS* ~ identifier ~ INLINE_WS* ~ knot_params?
///                   ~ INLINE_WS* ~ type_annotation? }
/// ```
///
/// Two things here previously read differently from what the code below
/// does (#2695) — verified by driving the parser, not by inferring from this
/// comment:
///
/// - Whitespace after `=` is **optional** (`INLINE_WS*`, not `+`): the body
///   is `p.bump()` then `p.skip_ws()`, and `skip_ws` consumes zero or more
///   trivia tokens. `=c` (no space before the name) parses as a stitch.
/// - The `!("=" | ">")` lookahead is **trivia-skipping**, see
///   `at_stitch`. So whitespace between `=` and
///   the excluded character doesn't rescue it: `= > j` and `= = k` are
///   excluded exactly like the tight `=>`/`==` forms are, not just those.
///
/// Whitespace-free (and leading-whitespace) stitch headers are not
/// hypothetical: they're checked in as real-world ink in the `tests_github`
/// corpus (`crates/internal/brink-test-harness/tests/integration/corpus_report.rs:169`
/// walks `["tier1", "tier2", "tier3", "tests_github"]`) —
/// `tests/tests_github/mifu67__august/Assets/Dialogue/home-clues.ink:13`
/// (`=julian`) and `:9` (` =no_julian`), both divert targets from the block
/// above, plus
/// `tests/tests_patched/Boyquotes__signal_creek/assets/alpha/ink_alpha/bandn/rina.ink:60`
/// (`=saynothing`, target of `-> saynothing` on line 58) and seven more
/// whitespace-free/indented headers in that same file. The current code's
/// optional-whitespace behavior above is corroborated by that real ink, not
/// merely un-contradicted by tier1-3.
///
/// `at_stitch` is unchanged here — whether stitch headers *should* require
/// whitespace after `=` stays out of this comment's fence. But tightening
/// `at_stitch` to require whitespace (matching the old, wrong `INLINE_WS+`
/// prose) would be a corpus regression, not an open design question: it
/// would fail to parse the `tests_github`/`tests_patched` files cited above,
/// which parser smoke tests and lossless roundtrip validation already cover
/// (`docs/book/src/contributing/test-corpus.md` §"GitHub corpus").
fn stitch_header(p: &mut Parser<'_, '_>) {
    p.start_node(STITCH_HEADER);
    p.bump(); // EQ (we already checked it's not `==` or `=>`)
    p.skip_ws();
    p.start_node(IDENTIFIER);
    p.expect_ident_or_keyword();
    p.finish_node();
    p.skip_ws();

    if p.current() == L_PAREN {
        knot_params(p);
        p.skip_ws();
    }

    // Optional return type annotation (NG-C, issue #1489, widened to
    // stitches by #1509): `= name(params): type`. Same TM-2 grammar
    // position as `knot_header`'s — a stitch header just has no trailing
    // `===` to eat afterward.
    if at_type_annotation(p) {
        type_annotation(p);
    }

    p.finish_node();
}

/// Parse the body of a stitch (lines until next stitch, knot, or EOF).
///
/// Same inline-declaration logic as `knot_body`.
fn stitch_body(p: &mut Parser<'_, '_>) {
    p.start_node(STITCH_BODY);
    loop {
        p.skip_ws();
        if p.at_eof() || at_knot(p) || at_stitch(p) {
            break;
        }
        if super::declaration::at_declaration(p) && !super::declaration::at_inline_declaration(p) {
            break;
        }
        let before = p.pos();
        if super::declaration::at_inline_declaration(p) {
            p.up_to_header(|p| super::declaration::declaration(p, false));
        } else {
            p.up_to_header(super::story::line);
        }
        if p.pos() == before {
            p.error_recover("unexpected token in stitch body");
        }
    }
    p.finish_node();
}

/// Consume any mix of `EQ_EQ` and `EQ` tokens (for knot header equals runs).
fn eat_extra_equals(p: &mut Parser<'_, '_>) {
    while p.current() == EQ_EQ || p.current() == EQ {
        p.bump();
    }
}
