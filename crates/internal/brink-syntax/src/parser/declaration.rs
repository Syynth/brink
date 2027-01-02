use crate::SyntaxKind::{
    BLOCK_COMMENT, COLON, COMMA, CONST_DECL, EQ, EXTERNAL_DECL, FILE_PATH, FUNCTION_PARAM_LIST,
    HASH, IDENT, IDENTIFIER, IMPORT_ITEM, IMPORT_LIST, IMPORT_MODULE, IMPORT_STMT, INCLUDE_STMT,
    INTEGER, KW_CONST, KW_EXTERNAL, KW_IMPORT, KW_INCLUDE, KW_LIST, KW_VAR, L_BRACE, L_PAREN,
    LINE_COMMENT, LIST_DECL, LIST_DEF, LIST_MEMBER, LIST_MEMBER_OFF, LIST_MEMBER_ON, MINUS,
    NEWLINE, R_BRACE, R_PAREN, STRUCT_DECL, STRUCT_FIELD_DECL, VAR_DECL,
};

use super::Parser;
use super::expression::skip_balanced;
use super::logic::leftover;
use super::types::{at_type_annotation, type_annotation, type_expr};

/// Parse `INCLUDE filepath\n`.
///
/// ```text
/// include_statement = { "INCLUDE" ~ INLINE_WS* ~ file_path }
/// file_path = { (!(NEWLINE | COMMENT) ~ ANY)+ }
/// ```
///
/// Whitespace after `INCLUDE` is **optional** (`INLINE_WS*`, not `+`) —
/// the body is `p.bump()` then `p.skip_ws()`, and `skip_ws` consumes zero
/// or more trivia tokens (the same notation-vs-code gap #2695 fixed in
/// `knot.rs`'s `stitch_header`, swept for siblings by #2707). Unlike
/// `VAR`/`CONST`/`LIST`/`EXTERNAL` below, the zero-whitespace form here is
/// actually reachable, not just theoretically implied by the code: `file_path`
/// can start with a non-identifier character (e.g. `.` or `/`), so
/// `INCLUDE../shared.ink` lexes as `KW_INCLUDE` followed immediately by the
/// path — not fused into one identifier token — and is driven directly by
/// `include_no_whitespace_after_keyword` in `tests/declaration/cst.rs`.
pub(crate) fn include_statement(p: &mut Parser<'_, '_>) {
    p.start_node(INCLUDE_STMT);
    p.bump_keyword(); // KW_INCLUDE
    p.skip_ws();

    // file_path: everything until the line ends, or a comment starts
    p.start_node(FILE_PATH);
    if p.at_eof() || p.nth_raw(0) == NEWLINE {
        p.error("expected file path".into());
    }
    while !p.at_eof() && !matches!(p.nth_raw(0), NEWLINE | LINE_COMMENT | BLOCK_COMMENT) {
        p.bump();
    }
    p.finish_node();
    p.skip_ws();

    if p.at(NEWLINE) {
        p.bump();
    }
    p.finish_node();
}

/// The end of a declaration's line. `errors` is as in [`leftover`].
fn end_of_line(p: &mut Parser<'_, '_>, in_branch: bool, errors: usize) {
    p.skip_ws();
    leftover(p, in_branch, errors, "declaration");
    if p.at(NEWLINE) {
        p.bump();
    }
}

/// Parse an `IMPORT` statement (M-2, docs/modules-spec.md §2), both forms:
///
/// ```text
/// import_statement = { "IMPORT" ~ INLINE_WS* ~ (import_list ~ "FROM" ~ module | module) ~ NEWLINE }
/// import_list      = { "{" ~ import_item ~ ("," ~ import_item)* ~ "}" }
/// import_item      = { identifier ~ ("AS" ~ identifier)? }
/// module           = { identifier }
/// ```
///
/// `FROM`/`AS` are contextual soft keywords (plain `IDENT`s everywhere
/// else); only `IMPORT` is a reserved token. Grammar is always superset-
/// parsed; the brink-dialect gate rejects the whole statement under
/// strict-ink downstream (the `#@module` precedent).
///
/// Whitespace after `IMPORT` is **optional** (`INLINE_WS*`, not `+`) — same
/// notation-vs-code gap #2695 fixed in `knot.rs`, swept here by #2707: the
/// body is `p.bump()` then `p.skip_ws()` (zero or more). The bare-list form
/// makes this reachable, not just a code-vs-comment technicality: `{` isn't
/// an identifier character, so `IMPORT{a}` lexes as `KW_IMPORT` then
/// `L_BRACE` with nothing to fuse into — driven directly by
/// `import_no_whitespace_after_keyword` in `tests/declaration/cst.rs`. The
/// qualified form (`IMPORT mod`) is like `VAR`/`CONST`/`LIST` below: the
/// module name is a bare identifier, so it fuses with `IMPORT` into one
/// token with zero whitespace and the zero-ws case can't be driven there.
fn import_statement(p: &mut Parser<'_, '_>, in_branch: bool) {
    let errors = p.errors.len();
    p.start_node(IMPORT_STMT);
    p.bump_keyword(); // KW_IMPORT
    p.skip_ws();

    if p.at(L_BRACE) {
        // Bare form: `IMPORT { a, b AS c } FROM mod`.
        import_list(p);
        p.skip_ws();
        if p.at_kw_text("FROM") {
            p.bump(); // contextual `FROM`
        } else {
            p.error("expected `FROM` after import list".into());
        }
        p.skip_ws();
        import_module(p);
    } else {
        // Qualified form: `IMPORT mod`.
        import_module(p);
    }

    end_of_line(p, in_branch, errors);
    p.finish_node();
}

/// Parse the `{ a, b AS c }` name list of a bare-form import.
fn import_list(p: &mut Parser<'_, '_>) {
    p.start_node(IMPORT_LIST);
    p.bump(); // L_BRACE
    p.skip_ws();
    if !p.at(R_BRACE) {
        import_item(p);
        loop {
            p.skip_ws();
            if !p.eat(COMMA) {
                break;
            }
            p.skip_ws();
            if p.at(R_BRACE) {
                break; // trailing comma tolerated
            }
            import_item(p);
        }
    }
    p.skip_ws();
    p.expect(R_BRACE);
    p.finish_node();
}

/// Parse one `name` or `name AS alias` import item.
fn import_item(p: &mut Parser<'_, '_>) {
    p.start_node(IMPORT_ITEM);
    p.start_node(IDENTIFIER);
    p.expect_ident_or_keyword();
    p.finish_node();
    p.skip_ws();
    if p.at_kw_text("AS") {
        p.bump(); // contextual `AS`
        p.skip_ws();
        p.start_node(IDENTIFIER);
        p.expect_ident_or_keyword();
        p.finish_node();
    }
    p.finish_node();
}

/// Parse the module name of an import (both forms).
fn import_module(p: &mut Parser<'_, '_>) {
    p.start_node(IMPORT_MODULE);
    p.start_node(IDENTIFIER);
    p.expect_ident_or_keyword();
    p.finish_node();
    p.finish_node();
}

/// Parse `EXTERNAL ident(params)\n`.
///
/// ```text
/// external_declaration = { "EXTERNAL" ~ INLINE_WS* ~ identifier ~ "(" ~ function_param_list? ~ ")" ~ NEWLINE }
/// ```
///
/// Whitespace after `EXTERNAL` is **optional** (`INLINE_WS*`, not `+`) —
/// same notation-vs-code gap #2695 fixed in `knot.rs`, swept here by #2707:
/// the body is `p.bump()` then `p.skip_ws()` (zero or more). The
/// zero-whitespace form is lexically unreachable, though: `EXTERNAL` and
/// the identifier that follows are both scanned by the same
/// identifier-character loop (`lexer::ident::scan_ident` +
/// `classify_keyword`), so `EXTERNALfoo` lexes as one `IDENT` token, not
/// `KW_EXTERNAL` followed by `IDENT` — there's no whitespace-free input
/// that reaches this function as a declaration at all (`VARx` is the same
/// shape, #2707). The comment still states the parser's actual
/// zero-or-more policy rather than an artifact of what's reachable; the
/// fusion itself is pinned by `external_no_whitespace_keyword_fuses` in
/// `tests/declaration/cst.rs`.
fn external_declaration(p: &mut Parser<'_, '_>, in_branch: bool) {
    let errors = p.errors.len();
    p.start_node(EXTERNAL_DECL);
    p.bump_keyword(); // KW_EXTERNAL
    p.skip_ws();
    // Ink keywords are contextual — an external may be named after an operator
    // keyword (e.g. `EXTERNAL has(item)`). C# `IdentifierWithMetadata` imposes
    // no reserved-word check, so `has`/`and`/`mod`/etc. are valid names here.
    p.start_node(IDENTIFIER);
    p.expect_ident_or_keyword();
    p.finish_node();
    p.skip_ws();
    p.expect(L_PAREN);
    p.skip_ws();

    if p.at_ident_or_keyword() {
        function_param_list(p);
    }

    p.skip_ws();
    p.expect(R_PAREN);
    end_of_line(p, in_branch, errors);
    p.finish_node();
}

/// Parse `function_param_list = { identifier ~ ("," ~ identifier)* }`.
fn function_param_list(p: &mut Parser<'_, '_>) {
    p.start_node(FUNCTION_PARAM_LIST);
    p.start_node(IDENTIFIER);
    p.bump(); // first identifier (IDENT or contextual keyword)
    p.finish_node();
    loop {
        p.skip_ws();
        if !p.eat(COMMA) {
            break;
        }
        p.skip_ws();
        p.start_node(IDENTIFIER);
        p.expect_ident_or_keyword();
        p.finish_node();
    }
    p.finish_node();
}

/// Parse `VAR ident = expr\n`.
///
/// ```text
/// var_declaration = { "VAR" ~ INLINE_WS* ~ identifier ~ INLINE_WS* ~ "=" ~ INLINE_WS* ~ expression ~ NEWLINE }
/// ```
///
/// Whitespace after `VAR` is **optional** (`INLINE_WS*`, not `+`) — same
/// notation-vs-code gap #2695 fixed in `knot.rs`, swept here by #2707: the
/// body is `p.bump()` then `p.skip_ws()` (zero or more). As with
/// `external_declaration` above, the zero-whitespace form is lexically
/// unreachable: `VAR` and the identifier are both scanned by the same
/// identifier-character loop, so `VARx` lexes as one `IDENT` token, never
/// `KW_VAR` + `IDENT` — pinned by `var_no_whitespace_keyword_fuses` in
/// `tests/declaration/cst.rs`.
fn var_declaration(p: &mut Parser<'_, '_>, in_branch: bool) {
    let errors = p.errors.len();
    p.start_node(VAR_DECL);
    p.bump(); // KW_VAR
    p.skip_ws();
    p.start_node(IDENTIFIER);
    p.expect(IDENT);
    p.finish_node();
    // Optional type annotation (TM-2, docs/typed-mode-spec.md §3):
    // `VAR name: type = expr`.
    if at_type_annotation(p) {
        type_annotation(p);
    }
    p.skip_ws();
    p.expect(EQ);
    p.skip_ws();
    super::expression::expression(p);
    end_of_line(p, in_branch, errors);
    p.finish_node();
}

/// Parse `CONST ident = expr\n`.
///
/// ```text
/// const_declaration = { "CONST" ~ INLINE_WS* ~ identifier ~ type_annotation? ~ INLINE_WS* ~ "=" ~ INLINE_WS* ~ expression ~ NEWLINE }
/// ```
///
/// Whitespace after `CONST` is **optional** (`INLINE_WS*`, not `+`) — same
/// notation-vs-code gap #2695 fixed in `knot.rs`, swept here by #2707: the
/// body is `p.bump()` then `p.skip_ws()` (zero or more). As with
/// `external_declaration` above, the zero-whitespace form is lexically
/// unreachable: `CONST` and the identifier are both scanned by the same
/// identifier-character loop, so `CONSTx` lexes as one `IDENT` token, never
/// `KW_CONST` + `IDENT` — pinned by `const_no_whitespace_keyword_fuses` in
/// `tests/declaration/cst.rs`.
fn const_declaration(p: &mut Parser<'_, '_>, in_branch: bool) {
    let errors = p.errors.len();
    p.start_node(CONST_DECL);
    p.bump(); // KW_CONST
    p.skip_ws();
    p.start_node(IDENTIFIER);
    p.expect(IDENT);
    p.finish_node();
    // Optional type annotation (TM-2, docs/typed-mode-spec.md §3, "optional
    // anywhere"): `CONST name: type = expr`.
    if at_type_annotation(p) {
        type_annotation(p);
    }
    p.skip_ws();
    p.expect(EQ);
    p.skip_ws();
    super::expression::expression(p);
    end_of_line(p, in_branch, errors);
    p.finish_node();
}

/// Parse `LIST ident = list_def\n`.
///
/// ```text
/// list_declaration = { "LIST" ~ INLINE_WS* ~ identifier ~ INLINE_WS* ~ "=" ~ INLINE_WS* ~ list_definition ~ NEWLINE }
/// list_definition = { list_member ~ ("," ~ list_member)* }
/// list_member = { list_member_on | list_member_off }
/// list_member_on = {
///     "(" ~ identifier ~ list_member_value? ~ ")"
///   | "(" ~ identifier ~ ")" ~ list_member_value?
/// }
/// list_member_off = { identifier ~ list_member_value? }
/// list_member_value = { "=" ~ "-"? ~ integer }
/// ```
///
/// Whitespace after `LIST` is **optional** (`INLINE_WS*`, not `+`) — same
/// notation-vs-code gap #2695 fixed in `knot.rs`, swept here by #2707: the
/// body is `p.bump()` then `p.skip_ws()` (zero or more). As with
/// `external_declaration` above, the zero-whitespace form is lexically
/// unreachable: `LIST` and the identifier are both scanned by the same
/// identifier-character loop, so `LISTx` lexes as one `IDENT` token, never
/// `KW_LIST` + `IDENT` — pinned by `list_no_whitespace_keyword_fuses` in
/// `tests/declaration/cst.rs`.
fn list_declaration(p: &mut Parser<'_, '_>, in_branch: bool) {
    let errors = p.errors.len();
    p.start_node(LIST_DECL);
    p.bump(); // KW_LIST
    p.skip_ws();
    p.start_node(IDENTIFIER);
    p.expect(IDENT);
    p.finish_node();
    p.skip_ws();
    p.expect(EQ);
    skip_line_breaks(p);
    list_definition(p);
    end_of_line(p, in_branch, errors);
    p.finish_node();
}

/// The members of a list. As in ink, they can be on several lines: a line
/// can break after the `=` and on either side of a comma.
fn list_definition(p: &mut Parser<'_, '_>) {
    p.start_node(LIST_DEF);
    list_member(p);
    while at_comma_after_line_breaks(p) {
        skip_line_breaks(p);
        p.expect(COMMA);
        skip_line_breaks(p);
        list_member(p);
    }
    p.finish_node();
}

/// Whether the next thing that isn't a line break is a comma.
fn at_comma_after_line_breaks(p: &Parser<'_, '_>) -> bool {
    let mut n = 0;
    while p.nth(n) == NEWLINE {
        n += 1;
    }
    p.nth(n) == COMMA
}

fn list_member(p: &mut Parser<'_, '_>) {
    p.start_node(LIST_MEMBER);
    if p.current() == L_PAREN {
        // list_member_on: (ident), (ident = int) or (ident) = int
        p.start_node(LIST_MEMBER_ON);
        p.bump(); // (
        p.skip_ws();
        // Ink keywords are contextual — they may appear as list member names.
        // C# reference: InkParser_Logic.cs treats list item names as plain identifiers.
        p.expect_ident_or_keyword();
        p.skip_ws();
        if p.eat(R_PAREN) {
            list_member_value(p);
        } else {
            list_member_value(p);
            p.skip_ws();
            p.expect(R_PAREN);
        }
        p.finish_node();
    } else {
        // list_member_off: ident or ident = int
        p.start_node(LIST_MEMBER_OFF);
        p.expect_ident_or_keyword();
        list_member_value(p);
        p.finish_node();
    }
    p.finish_node();
}

/// Parse a list member's `= int` or `= -int`, if there is one.
fn list_member_value(p: &mut Parser<'_, '_>) {
    p.skip_ws();
    if p.eat(EQ) {
        p.skip_ws();
        p.eat(MINUS);
        p.skip_ws();
        p.expect(INTEGER);
    }
}

/// Parse `STRUCT Name = #{ field: type, … }\n` (TM-4b,
/// docs/typed-mode-spec.md §6, decl syntax amended PR #622).
///
/// The body takes the same braced `#{…}` shape as the construction literal,
/// with types in value position — single-line legal, trailing comma
/// allowed. Top-level only (unlike `VAR`/`CONST`/`LIST`, which C# allows at
/// any statement level) — a struct shape is a project-wide type
/// declaration, not knot-body state.
///
/// ```text
/// struct_declaration = { "STRUCT" ~ IDENT ~ "=" ~ "#" ~ "{" ~ struct_field_decl_list? ~ "}" ~ NEWLINE }
/// struct_field_decl_list = { struct_field_decl ~ ("," ~ struct_field_decl)* ~ ","? }
/// struct_field_decl = { IDENT ~ ":" ~ type_expr }
/// ```
pub(crate) fn struct_declaration(p: &mut Parser<'_, '_>) {
    let errors = p.errors.len();
    p.start_node(STRUCT_DECL);
    p.bump(); // "STRUCT" (IDENT, contextual — see `at_struct_decl`)
    p.skip_ws();
    p.start_node(IDENTIFIER);
    p.expect(IDENT);
    p.finish_node();
    p.skip_ws();
    p.expect(EQ);
    p.skip_ws();
    p.expect(HASH);
    p.skip_ws();
    p.bump_assert(L_BRACE);
    if p.at_depth_limit() {
        p.error("nesting depth limit exceeded".into());
        skip_balanced(p, L_BRACE, R_BRACE);
        p.finish_node();
        return;
    }
    p.depth += 1;
    skip_line_breaks(p);
    if p.current() != R_BRACE {
        struct_field_decl(p);
        loop {
            skip_line_breaks(p);
            if !p.eat(COMMA) {
                break;
            }
            skip_line_breaks(p);
            if p.current() == R_BRACE {
                break; // trailing comma
            }
            struct_field_decl(p);
        }
    }
    skip_line_breaks(p);
    p.expect(R_BRACE);
    p.depth -= 1;
    end_of_line(p, false, errors);
    p.finish_node();
}

/// Skip whitespace, comments and line breaks, where a declaration can go on
/// to the next line: in a `STRUCT` body (docs/typed-mode-spec.md §6) and
/// between the members of a `LIST`. Everywhere else a line break ends the
/// line, so `Parser::skip_ws` never takes one. The tokens stay in the
/// declaration's subtree, so the source round-trips.
fn skip_line_breaks(p: &mut Parser<'_, '_>) {
    loop {
        p.skip_ws();
        if p.current() == NEWLINE {
            p.bump();
        } else {
            break;
        }
    }
}

/// `field : type_expr` — one field of a `STRUCT` declaration's body.
fn struct_field_decl(p: &mut Parser<'_, '_>) {
    p.start_node(STRUCT_FIELD_DECL);
    p.start_node(IDENTIFIER);
    p.expect_ident_or_keyword();
    p.finish_node();
    p.skip_ws();
    p.expect(COLON);
    p.skip_ws();
    type_expr(p);
    p.finish_node();
}

/// Returns `true` if the current token starts a `STRUCT` declaration
/// (TM-4b) — a contextual (soft) keyword check like T1b's `if`/`while`/
/// `for`: `STRUCT` stays a plain `IDENT` everywhere else, so an existing
/// knot/variable/function named `STRUCT` is byte-for-byte unaffected. Full
/// four-token lookahead (`STRUCT` `IDENT` `=` `#{`) disambiguates from any
/// other use of the bare word. (Struct construction literals need no such
/// helper — `expression.rs`'s atom parser peeks `IDENT` `#` `{` inline,
/// which is unambiguous in expression position.)
pub(crate) fn at_struct_decl(p: &Parser<'_, '_>) -> bool {
    p.at_kw_text("STRUCT")
        && p.nth(1) == IDENT
        && p.nth(2) == EQ
        && p.nth(3) == HASH
        && p.nth(4) == L_BRACE
}

/// Returns `true` if the current token starts a declaration.
pub(crate) fn at_declaration(p: &Parser<'_, '_>) -> bool {
    matches!(
        p.keyword(),
        KW_INCLUDE | KW_IMPORT | KW_EXTERNAL | KW_VAR | KW_CONST | KW_LIST
    )
}

/// Returns `true` if the current token starts a declaration that can appear
/// inside a knot/stitch body or a `{…}` block. ink allows `VAR`, `CONST`,
/// `LIST` and `EXTERNAL` wherever a statement can stand, and what follows
/// them still belongs to the body they're in.
pub(crate) fn at_inline_declaration(p: &Parser<'_, '_>) -> bool {
    matches!(
        p.keyword(),
        KW_VAR | KW_CONST | KW_LIST | KW_EXTERNAL | KW_INCLUDE
    )
}

/// Dispatch to the correct declaration parser. `in_branch` is whether it's in
/// a `{…}`, whose `}` can be on the same line.
pub(crate) fn declaration(p: &mut Parser<'_, '_>, in_branch: bool) {
    match p.keyword() {
        KW_INCLUDE => include_statement(p),
        KW_IMPORT => import_statement(p, in_branch),
        KW_EXTERNAL => external_declaration(p, in_branch),
        KW_VAR => var_declaration(p, in_branch),
        KW_CONST => const_declaration(p, in_branch),
        KW_LIST => list_declaration(p, in_branch),
        _ => {
            p.error("expected declaration".into());
        }
    }
}
