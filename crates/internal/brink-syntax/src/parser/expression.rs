use crate::SyntaxKind::{
    self, AMP_AMP, ARRAY_LITERAL, BANG, BANG_EQ, BANG_QUESTION, BOOLEAN_LIT, CALL_EXPR, CARET,
    COLON, COMMA, DIVERT, DIVERT_TARGET_EXPR, DOT, EOF, EQ, EQ_EQ, FIELD_ACCESS_EXPR, FLOAT,
    FLOAT_LIT, FN_LITERAL, FUNCTION_CALL, GT, GT_EQ, HASH, IDENT, IDENTIFIER, INDEX_EXPR,
    INFIX_EXPR, INTEGER, INTEGER_LIT, KW_AND, KW_DONE, KW_END, KW_FALSE, KW_HAS, KW_HASNT, KW_MOD,
    KW_NOT, KW_OR, KW_REF, KW_TRUE, L_BRACE, L_BRACKET, L_PAREN, LIST_EXPR, LT, LT_EQ, MAP_ENTRY,
    MAP_LITERAL, MINUS, MINUS_EQ, NEWLINE, PAREN_EXPR, PATH, PERCENT, PIPE, PLUS, PLUS_EQ,
    POSTFIX_EXPR, PREFIX_EXPR, QUESTION, QUOTE, R_BRACE, R_BRACKET, R_PAREN, RANGE_EXPR, REF_EXPR,
    SLASH, STAR, STRING_LIT, STRUCT_FIELD_INIT, STRUCT_LITERAL,
};

use super::Parser;

/// Precedence levels for Pratt parsing (higher binds tighter).
///
/// These are ink's own levels (`RegisterExpressionOperators` in its parser),
/// and they aren't the usual ones: `and` and `or` share a level, and so do
/// `==` and `<`, but `-` is tighter than `+`, `/` than `*`, and `%` than `/`.
/// So `2 * 7 / 2` is `2 * (7 / 2)` (#3888). The `.brink` parser has its own.
///
/// Bare `=` is NOT in the Pratt table -- assignment is handled by `logic_line`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[repr(u8)]
enum Prec {
    None = 0,
    Assign = 1,  // +=, -=
    Logical = 2, // and, &&, or, ||
    Compare = 3, // ==, !=, <, >, <=, >=
    ListOps = 4, // has, hasnt, ?, !?, ^ (list intersection in ink, not power)
    Range = 5,   // .., ..= (NS-A5 — binds tighter than ==, so `r == 1..5`
    // compares against the range; looser than +, so
    // `lo..hi+1` ranges to the sum)
    Add = 6,  // +
    Sub = 7,  // -
    Mul = 8,  // *
    Div = 9,  // /
    Mod = 10, // %, mod
    Prefix = 11, // -, !, not (unary)
              // Postfix (++, --) is handled without a Prec value — bumped directly in the loop.
}

/// Return the infix precedence and whether the operator is right-associative.
/// All of ink's are left-associative.
fn infix_binding_power(kind: SyntaxKind) -> Option<(Prec, bool)> {
    Some(match kind {
        // Assignment compound ops
        PLUS_EQ | MINUS_EQ => (Prec::Assign, true),
        AMP_AMP | KW_AND | KW_OR => (Prec::Logical, false),
        EQ_EQ | BANG_EQ | LT | GT | LT_EQ | GT_EQ => (Prec::Compare, false),
        QUESTION | BANG_QUESTION | KW_HAS | KW_HASNT | CARET => (Prec::ListOps, false),
        PLUS => (Prec::Add, false),
        MINUS => (Prec::Sub, false),
        STAR => (Prec::Mul, false),
        SLASH => (Prec::Div, false),
        PERCENT | KW_MOD => (Prec::Mod, false),
        _ => return None,
    })
}

/// Returns `true` if `kind` is a prefix operator.
fn is_prefix_op(kind: SyntaxKind) -> bool {
    matches!(kind, MINUS | BANG | KW_NOT)
}

/// Parse an expression using Pratt parsing.
pub(crate) fn expression(p: &mut Parser<'_, '_>) {
    expression_bp(p, Prec::None);
}

/// Whether what comes next is an expression and then a `:`, as in a branch's
/// condition. If not, it's text: ink too tries the expression first, and
/// `- He said: no` isn't one.
pub(crate) fn expression_then_colon(p: &mut Parser<'_, '_>) -> bool {
    p.try_ahead(|ahead| {
        let start = ahead.pos();
        expression(ahead);
        ahead.pos() > start && ahead.current() == COLON && ahead.errors.is_empty()
    })
}

/// Pratt expression parser core.
#[expect(
    clippy::too_many_lines,
    reason = "one commented arm per operator family — the NS-A5 range arm \
              pushed this just past 100; splitting the loop would obscure \
              the single Pratt structure"
)]
fn expression_bp(p: &mut Parser<'_, '_>, min_bp: Prec) {
    let checkpoint = p.checkpoint();

    // -- Prefix --
    if is_prefix_op(p.current()) {
        // For MINUS, only treat as prefix if not followed by `>` (that would be DIVERT,
        // but the lexer handles this already by emitting DIVERT for `->`)
        p.start_node_at(checkpoint, PREFIX_EXPR);
        p.skip_ws();
        p.bump(); // operator
        p.skip_ws();
        expression_bp(p, Prec::Prefix);
        p.finish_node();
    } else {
        // -- Atom --
        if !atom(p) {
            return;
        }
    }

    loop {
        p.skip_ws();

        // -- Postfix --
        // Both `++` and `--` are two adjacent tokens (no whitespace between them).
        // The lexer emits individual PLUS/MINUS tokens; the parser detects pairs.
        if p.current() == PLUS && p.nth_raw(1) == PLUS {
            p.start_node_at(checkpoint, POSTFIX_EXPR);
            p.bump(); // first +
            p.bump(); // second +
            p.finish_node();
            continue;
        }
        if p.current() == MINUS && p.nth_raw(1) == MINUS {
            p.start_node_at(checkpoint, POSTFIX_EXPR);
            p.bump(); // first -
            p.bump(); // second -
            p.finish_node();
            continue;
        }

        // Postfix indexing: `a[0]`, `m["k"]`, chained `grid[y][x]` (T1b §4).
        // Follows any primary expression — no clash with choice-label
        // brackets, which never immediately follow an expression here.
        if p.current() == L_BRACKET {
            p.start_node_at(checkpoint, INDEX_EXPR);
            index_bracket(p);
            p.finish_node();
            continue;
        }

        // Postfix field access: `base.field` (TM-4b, docs/typed-mode-spec.md
        // §6). Only reached where the existing dotted-`PATH` grammar doesn't
        // already cover the shape: a bare `ident.ident…` chain is greedily
        // consumed whole by `divert::path` inside `atom()`, so by the time
        // this loop runs there is no leftover `.field` to see — that
        // ambiguous case (`p.x` where `p` might be a variable *or* the head
        // of a static dotted path like `knot.stitch`) is resolved by
        // `brink-analyzer`'s resolution fallback, not by new grammar. This
        // arm only fires after a non-`PATH` primary — a `STRUCT_LITERAL`, an
        // `INDEX_EXPR`, a parenthesized/call expression — where `.field` is
        // unambiguously field access. Chains (`base.field.field2`) fall out
        // for free: the loop just runs again.
        if p.current() == DOT && p.nth(1) == IDENT {
            p.start_node_at(checkpoint, FIELD_ACCESS_EXPR);
            p.bump(); // .
            p.skip_ws();
            p.start_node(IDENTIFIER);
            p.bump(); // field name
            p.finish_node();
            p.finish_node();
            continue;
        }

        // Postfix call attempt on a non-bare-name callee: `expr(args…)`.
        // The bare-name shape (`ident` immediately followed by `(`) is
        // already fully consumed by `function_call` in `atom()` before this
        // loop ever runs, so reaching `(` here means the callee just parsed
        // is something else — an `INDEX_EXPR`, `FIELD_ACCESS_EXPR`,
        // `PAREN_EXPR`, a chained `FUNCTION_CALL` result, etc. Direct-call
        // syntax is RULED (t1c-spec §3) to a bare variable/temp/param
        // callee only — dispatch through a computed callee is the
        // Explicit `call(f, args…)` form instead, and "method-call syntax"
        // is explicitly out of T1c (§10) — so this is never a legal
        // construct. Parse it anyway (mirrors `FUNCTION_CALL`'s shape)
        // rather than leaving `(args…)` unconsumed: today that tail
        // silently reappears as trailing prose TEXT on the content line,
        // corrupting output on top of dropping the call entirely (issue
        // #869's "silent no-op" class — confirmed on all three
        // non-bare-name callee shapes by the npc-fsm/behavior-tree tier1
        // corpus fixtures). `brink-ir`'s HIR lowering turns this into a
        // loud E104 diagnostic instead of a silent drop.
        if p.current() == L_PAREN {
            p.start_node_at(checkpoint, CALL_EXPR);
            p.bump(); // (
            p.skip_ws();
            if p.current() != R_PAREN {
                super::divert::arg_list(p);
            }
            p.skip_ws();
            p.expect(R_PAREN);
            p.finish_node();
            continue;
        }

        // `..` / `..=` — range literal (NS-A5, docs/stdlib-spec.md §7).
        // Two adjacent DOT tokens (same raw-adjacency trick as `++`/`||`;
        // the lexer never merges them — `1..5` lexes INTEGER DOT DOT
        // INTEGER because a float requires a digit after its dot), plus an
        // adjacent EQ for the inclusive form. Non-associative in spirit:
        // the right operand is parsed AT `Prec::Range`, so `a..b..c` nests
        // only leftward — `(a..b)..c` — and dies in the analyzer (a range
        // bound must be an int, never a range).
        if p.current() == DOT && p.nth_raw(1) == DOT {
            let prec = Prec::Range;
            if prec <= min_bp {
                break;
            }
            let inclusive = p.nth_raw(2) == EQ;
            p.start_node_at(checkpoint, RANGE_EXPR);
            p.bump(); // first .
            p.bump(); // second .
            if inclusive {
                p.bump(); // =
            }
            p.skip_ws();
            expression_bp(p, prec);
            p.finish_node();
            continue;
        }

        // `||` — two adjacent PIPE tokens = logical OR
        if p.current() == PIPE && p.nth_raw(1) == PIPE {
            let (prec, right_assoc) = (Prec::Logical, false);
            if prec < min_bp || (prec == min_bp && !right_assoc) {
                break;
            }
            p.start_node_at(checkpoint, INFIX_EXPR);
            p.bump(); // first |
            p.bump(); // second |
            p.skip_ws();
            expression_bp(p, Prec::Logical);
            p.finish_node();
            continue;
        }

        // -- Infix --
        let Some((prec, right_assoc)) = infix_binding_power(p.keyword()) else {
            break;
        };

        // For MINUS, ensure it's not `->` (DIVERT) -- already handled by lexer
        // For PLUS, ensure it's not `+=` -- already handled by lexer

        if prec < min_bp {
            break;
        }
        if prec == min_bp && !right_assoc {
            break;
        }

        p.start_node_at(checkpoint, INFIX_EXPR);
        p.skip_ws();
        p.bump_keyword(); // operator
        p.skip_ws();
        expression_bp(p, prec);
        p.finish_node();
    }
}

/// Parse an atom. Returns `false` if no atom was found.
fn atom(p: &mut Parser<'_, '_>) -> bool {
    match p.current() {
        // Parenthesized expression or list expression
        // list_expr = ( dotted_id, dotted_id, ... ) -- needs lookahead
        // paren_expr = ( expression )
        // function_call = ident ( args ) -- handled below under IDENT
        L_PAREN => {
            // Disambiguate: list_expr if `(` is followed by `)` or by ident with comma/dot
            // before any operator. We use a simple heuristic: if after `(` we see
            // IDENT DOT or IDENT COMMA or `)`, it's a list_expr.
            if looks_like_list_expr(p) {
                list_expr(p);
            } else {
                paren_expr(p);
            }
            true
        }

        // Divert target expression: `-> target` (in expression context)
        DIVERT => {
            divert_target_expr(p);
            true
        }

        // `ref lvalue-path` — path-projection creation (T1e §2,
        // docs/t1e-spec.md). Expression position, same superset-grammar
        // rule as the sigil family below: `brink-syntax` always parses it;
        // whether the position is legal (ref-argument only — calls,
        // `#fn(…)`, `bind(…)` — never standalone) and whether the root is a
        // durable cell is `brink-analyzer`'s job.
        IDENT if at_ref_expr(p) => {
            ref_expr(p);
            true
        }

        // Identifier -- could be function_call, a struct construction
        // literal, or a plain (possibly dotted) identifier
        IDENT => {
            // function_call = ident ( args )
            if p.nth(1) == L_PAREN {
                function_call(p);
            } else if p.nth(1) == HASH && p.nth(2) == L_BRACE {
                // Name#{field: expr, …} — struct construction literal
                // (TM-4b, docs/typed-mode-spec.md §6). Self-identifying via
                // the leading shape name — unambiguous with the dotted-path
                // `IDENT` arm below, since a bare path never has `#{`
                // immediately following its first segment.
                struct_literal(p);
            } else {
                // dotted_identifier
                super::divert::path(p);
            }
            true
        }

        // Literals
        INTEGER => {
            p.start_node(INTEGER_LIT);
            p.bump();
            p.finish_node();
            true
        }
        FLOAT => {
            p.start_node(FLOAT_LIT);
            p.bump();
            p.finish_node();
            true
        }
        QUOTE => {
            string_literal(p);
            true
        }
        KW_TRUE | KW_FALSE => {
            p.start_node(BOOLEAN_LIT);
            p.bump();
            p.finish_node();
            true
        }

        // Function-value creation `#fn(name, args…)` (T1c §2) — expression
        // position only, same sigil-family rule as the collection literals
        // below. `fn` is a contextual (soft) keyword: a plain IDENT whose
        // text is checked here, so `fn` stays usable as an ordinary
        // identifier everywhere else.
        HASH if p.nth(1) == IDENT && p.nth_text(1) == "fn" && p.nth(2) == L_PAREN => {
            fn_literal(p);
            true
        }

        // Sigil collection literals (T1b §3) — expression position only.
        // Unambiguous: `#` never begins an expression in vanilla ink, and in
        // prose position `#` is always claimed by `tag::tags` before
        // expression parsing runs (docs/t1b-surface-spec.md §3).
        HASH if p.nth(1) == L_BRACKET => {
            array_literal(p);
            true
        }
        HASH if p.nth(1) == L_BRACE => {
            map_literal(p);
            true
        }

        _ => false,
    }
}

/// Whether the current `IDENT` is the keyword `ref`. Before an operand it is,
/// and otherwise it's a variable called `ref`, as in `ref + 1` or `ref and x`.
/// `ref(1)` calls a function of that name, and `ref (1)` doesn't.
fn at_ref_expr(p: &Parser<'_, '_>) -> bool {
    p.keyword() == KW_REF
        && match p.nth(1) {
            IDENT => infix_binding_power(p.nth_keyword(1)).is_none(),
            L_PAREN => p.nth_raw(1) != L_PAREN,
            INTEGER | FLOAT | QUOTE | KW_TRUE | KW_FALSE => true,
            _ => false,
        }
}

/// `ref` `operand` — one link of the T1e path-projection grammar
/// (docs/t1e-spec.md §2). `operand` reuses the ordinary Pratt parser at
/// `Prec::Prefix` (tightest), so it naturally picks up a bare path, a dotted
/// field chain, `[…]` indexing, or a mix (`ref party[leader].hp`) — those
/// postfix forms already parse as part of any primary expression (T1b §4,
/// TM-4b §6); nothing new needed here beyond the `ref` keyword itself.
fn ref_expr(p: &mut Parser<'_, '_>) {
    p.start_node(REF_EXPR);
    p.bump_keyword(); // `ref`
    p.skip_ws();
    expression_bp(p, Prec::Prefix);
    p.finish_node();
}

/// `[ index ]` — one link of a postfix indexing chain (T1b §4): `a[0]`,
/// chained `grid[y][x]`. Depth-guarded like [`paren_expr`] since nested
/// index brackets recurse through `expression()`. `pub(crate)` so
/// `logic::indexed_lvalue` can build the same `INDEX_EXPR` shape for
/// indexed-assignment lvalues (`a[0] = v`).
pub(crate) fn index_bracket(p: &mut Parser<'_, '_>) {
    p.bump(); // [
    if p.at_depth_limit() {
        p.error("nesting depth limit exceeded".into());
        skip_balanced(p, L_BRACKET, R_BRACKET);
        return;
    }
    p.depth += 1;
    p.skip_ws();
    expression(p);
    p.skip_ws();
    p.expect(R_BRACKET);
    p.depth -= 1;
}

/// `#[expr, expr, …]` — array sigil literal (T1b §3). Trailing comma and
/// the empty form `#[]` are both accepted.
fn array_literal(p: &mut Parser<'_, '_>) {
    p.start_node(ARRAY_LITERAL);
    p.bump(); // #
    p.skip_ws();
    p.bump_assert(L_BRACKET);
    if p.at_depth_limit() {
        p.error("nesting depth limit exceeded".into());
        skip_balanced(p, L_BRACKET, R_BRACKET);
        p.finish_node();
        return;
    }
    p.depth += 1;
    p.skip_ws();
    if p.current() != R_BRACKET {
        expression(p);
        loop {
            p.skip_ws();
            if !p.eat(COMMA) {
                break;
            }
            p.skip_ws();
            if p.current() == R_BRACKET {
                break; // trailing comma
            }
            expression(p);
        }
    }
    p.skip_ws();
    p.expect(R_BRACKET);
    p.depth -= 1;
    p.finish_node();
}

/// `#{key: expr, key: expr, …}` — map sigil literal (T1b §3). Trailing
/// comma and the empty form `#{}` are both accepted. Key expressions are
/// parsed generally here; the ratified key-domain restriction (int/string/
/// bool) is an analyzer/runtime concern, not a grammar one.
fn map_literal(p: &mut Parser<'_, '_>) {
    p.start_node(MAP_LITERAL);
    p.bump(); // #
    p.skip_ws();
    p.bump_assert(L_BRACE);
    if p.at_depth_limit() {
        p.error("nesting depth limit exceeded".into());
        skip_balanced(p, L_BRACE, R_BRACE);
        p.finish_node();
        return;
    }
    p.depth += 1;
    p.skip_ws();
    if p.current() != R_BRACE {
        map_entry(p);
        loop {
            p.skip_ws();
            if !p.eat(COMMA) {
                break;
            }
            p.skip_ws();
            if p.current() == R_BRACE {
                break; // trailing comma
            }
            map_entry(p);
        }
    }
    p.skip_ws();
    p.expect(R_BRACE);
    p.depth -= 1;
    p.finish_node();
}

/// `key : expr` — one entry of a map literal.
fn map_entry(p: &mut Parser<'_, '_>) {
    p.start_node(MAP_ENTRY);
    expression(p);
    p.skip_ws();
    p.expect(COLON);
    p.skip_ws();
    expression(p);
    p.finish_node();
}

/// `Name#{field: expr, …}` — struct construction literal (TM-4b,
/// docs/typed-mode-spec.md §6). Trailing comma and the empty form
/// `Name#{}` are both accepted, mirroring [`map_literal`]'s shape exactly
/// (the decl body mirrors this same shape, with types in value position).
fn struct_literal(p: &mut Parser<'_, '_>) {
    p.start_node(STRUCT_LITERAL);
    p.start_node(IDENTIFIER);
    p.bump(); // shape name (IDENT)
    p.finish_node();
    p.skip_ws();
    p.bump_assert(HASH);
    p.skip_ws();
    p.bump_assert(L_BRACE);
    if p.at_depth_limit() {
        p.error("nesting depth limit exceeded".into());
        skip_balanced(p, L_BRACE, R_BRACE);
        p.finish_node();
        return;
    }
    p.depth += 1;
    p.skip_ws();
    if p.current() != R_BRACE {
        struct_field_init(p);
        loop {
            p.skip_ws();
            if !p.eat(COMMA) {
                break;
            }
            p.skip_ws();
            if p.current() == R_BRACE {
                break; // trailing comma
            }
            struct_field_init(p);
        }
    }
    p.skip_ws();
    p.expect(R_BRACE);
    p.depth -= 1;
    p.finish_node();
}

/// `#fn(target, args…)` — function-value creation (T1c §2). `target` is a
/// (possibly dotted) static path — a name, never an expression; `args…` are
/// ordinary expressions binding a prefix of the target's declared params.
/// Trailing comma accepted, mirroring the sibling sigil literals. The
/// zero-arg form `#fn(name)` is legal grammar (legal semantics iff the
/// target has no `ref` params — an analyzer concern, E080).
fn fn_literal(p: &mut Parser<'_, '_>) {
    p.start_node(FN_LITERAL);
    p.bump(); // #
    p.skip_ws();
    p.bump_assert(IDENT); // the contextual `fn` keyword
    p.skip_ws();
    p.bump_assert(L_PAREN);
    if p.at_depth_limit() {
        p.error("nesting depth limit exceeded".into());
        skip_balanced(p, L_PAREN, R_PAREN);
        p.finish_node();
        return;
    }
    p.depth += 1;
    p.skip_ws();
    if p.current() != R_PAREN {
        if p.at_ident_or_keyword() {
            super::divert::path(p);
        } else {
            p.error("expected function name".into());
        }
        loop {
            p.skip_ws();
            if !p.eat(COMMA) {
                break;
            }
            p.skip_ws();
            if p.current() == R_PAREN {
                break; // trailing comma
            }
            expression(p);
        }
    }
    p.skip_ws();
    p.expect(R_PAREN);
    p.depth -= 1;
    p.finish_node();
}

/// `field: expr` — one entry of a struct construction literal.
fn struct_field_init(p: &mut Parser<'_, '_>) {
    p.start_node(STRUCT_FIELD_INIT);
    p.start_node(IDENTIFIER);
    p.expect_ident_or_keyword();
    p.finish_node();
    p.skip_ws();
    p.expect(COLON);
    p.skip_ws();
    expression(p);
    p.finish_node();
}

/// Error recovery: skip tokens until the matching `close` (the `open` token
/// has already been consumed) or EOF. Used when a depth-limited nested
/// construct bails out early — mirrors [`paren_expr`]'s recovery loop.
pub(crate) fn skip_balanced(p: &mut Parser<'_, '_>, open: SyntaxKind, close: SyntaxKind) {
    let mut depth = 1u32;
    while !p.at_eof() && depth > 0 {
        let k = p.current();
        if k == open {
            depth += 1;
            p.bump();
        } else if k == close {
            depth -= 1;
            if depth > 0 {
                p.bump();
            }
        } else {
            p.bump();
        }
    }
    if p.current() == close {
        p.bump();
    }
}

/// Heuristic: does `(` start a list expression rather than a paren expression?
///
/// `list_expr` = `(` `dotted_id` (`,` `dotted_id`)* `)`  or  `(` `)`
/// We look for: `( )` or `( IDENT [DOT IDENT]* , ...`
fn looks_like_list_expr(p: &Parser<'_, '_>) -> bool {
    // `()` is an empty list
    if p.nth(1) == R_PAREN {
        return true;
    }

    // Scan forward from nth(1) past dotted_identifier to see if next is , or )
    let mut i = 1;
    if p.nth(i) != IDENT {
        return false;
    }
    i += 1;
    // Skip dots
    while p.nth(i) == DOT && p.nth(i + 1) == IDENT {
        i += 2;
    }
    matches!(p.nth(i), COMMA | R_PAREN)
}

/// Parse `( expr )`.
fn paren_expr(p: &mut Parser<'_, '_>) {
    p.start_node(PAREN_EXPR);
    p.bump(); // (

    if p.at_depth_limit() {
        p.error("nesting depth limit exceeded".into());
        // Skip tokens until the matching `)` or EOF.
        let mut depth = 1u32;
        while !p.at_eof() && depth > 0 {
            match p.current() {
                L_PAREN => {
                    depth += 1;
                    p.bump();
                }
                R_PAREN => {
                    depth -= 1;
                    if depth > 0 {
                        p.bump();
                    }
                }
                _ => p.bump(),
            }
        }
        if p.current() == R_PAREN {
            p.bump();
        }
        p.finish_node();
        return;
    }

    p.depth += 1;
    p.skip_ws();
    expression(p);
    p.skip_ws();
    p.expect(R_PAREN);
    p.depth -= 1;
    p.finish_node();
}

/// Parse `( dotted_id, dotted_id, ... )`.
fn list_expr(p: &mut Parser<'_, '_>) {
    p.start_node(LIST_EXPR);
    p.bump(); // (
    p.skip_ws();
    if p.current() != R_PAREN {
        super::divert::path(p);
        loop {
            p.skip_ws();
            if !p.eat(COMMA) {
                break;
            }
            p.skip_ws();
            super::divert::path(p);
        }
    }
    p.skip_ws();
    p.expect(R_PAREN);
    p.finish_node();
}

/// Parse `-> dotted_identifier` (in expression context, for divert target values).
fn divert_target_expr(p: &mut Parser<'_, '_>) {
    p.start_node(DIVERT_TARGET_EXPR);
    p.bump(); // DIVERT `->`
    p.skip_ws();
    if matches!(p.keyword(), KW_DONE | KW_END) && p.nth(1) != DOT {
        p.start_node(PATH);
        p.bump_keyword();
        p.finish_node();
    } else {
        super::divert::path(p);
    }
    p.finish_node();
}

/// Parse `ident ( arg_list? )`.
fn function_call(p: &mut Parser<'_, '_>) {
    p.start_node(FUNCTION_CALL);
    // The identifier node
    p.start_node(IDENTIFIER);
    p.bump(); // IDENT
    p.finish_node();
    p.skip_ws();
    p.bump(); // (
    p.skip_ws();
    if p.current() != R_PAREN {
        super::divert::arg_list(p);
    }
    p.skip_ws();
    p.expect(R_PAREN);
    p.finish_node();
}

/// Parse a string literal: `"` `string_part`* `"`.
fn string_literal(p: &mut Parser<'_, '_>) {
    p.start_node(STRING_LIT);
    p.bump(); // opening QUOTE

    loop {
        match p.nth_raw(0) {
            QUOTE => {
                p.bump(); // closing QUOTE
                break;
            }
            L_BRACE => {
                // Inline logic inside string interpolation
                super::inline::inline_logic(p);
            }
            NEWLINE | EOF => {
                p.error("unterminated string literal".into());
                break;
            }
            _ => {
                // STRING_TEXT, STRING_ESCAPE, or any other token inside the string
                p.bump();
            }
        }
    }

    p.finish_node();
}
