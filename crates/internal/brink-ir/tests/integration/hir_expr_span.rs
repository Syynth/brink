//! `hir::expr_span`: the source range of an expression.

#![allow(clippy::expect_used, clippy::panic)]

use brink_ir::{Expr, FileId, HirFile, Stmt, expr_span};
use rowan::TextRange;

/// Lower one native `flow` body and hand back its first statement's
/// expression — the coalescing shapes this helper exists for are
/// produced only by the native frontend (`InfixOp::Coalesce`).
fn first_logic_expr(src: &str) -> Expr {
    let parse = brink_syntax_native::parse(src);
    assert!(parse.errors().is_empty(), "{:?}", parse.errors());
    let tree = parse.tree();
    let (hir, _manifest, _diag): (HirFile, _, _) = brink_frontend_native::lower(FileId(0), &tree);
    let knot = hir.knots.first().expect("one flow");
    for stmt in &knot.body.stmts {
        if let Stmt::Content(c) = stmt {
            for part in &c.parts {
                if let brink_ir::ContentPart::Interpolation(e) = part {
                    return e.clone();
                }
            }
        }
    }
    panic!("no inline expression found in {src}");
}

fn text(src: &str, range: TextRange) -> String {
    src[usize::from(range.start())..usize::from(range.end())].to_string()
}

#[test]
fn scalar_literals_carry_no_span() {
    assert_eq!(expr_span(&Expr::Int(5)), None);
    assert_eq!(expr_span(&Expr::Bool(true)), None);
    assert_eq!(expr_span(&Expr::Null), None);
}

#[test]
fn a_path_spans_itself() {
    let src = "flow main() {\n  {x}\n  -> END\n}\n";
    let e = first_logic_expr(src);
    let span = expr_span(&e).expect("path has a range");
    assert_eq!(text(src, span), "x");
}

#[test]
fn an_infix_spans_its_own_node() {
    let src = "flow main() {\n  {a or b}\n  -> END\n}\n";
    let e = first_logic_expr(src);
    let span = expr_span(&e).expect("an infix node carries its own range");
    assert_eq!(text(src, span), "a or b");
}

/// The #1517 fix, pinned: a chain whose trailing operand carries no
/// range of its own is still distinguishable from its own left spine,
/// because the span now comes from the infix node's own provenance
/// instead of the union of its subtree. This is the exact fixture that
/// used to collide, and the reason both side-table consumers needed a
/// collision-poisoning workaround.
#[test]
fn a_chain_and_its_left_spine_have_distinct_spans() {
    let src = "flow main() {\n  {a or b or 99}\n  -> END\n}\n";
    let e = first_logic_expr(src);
    let whole = expr_span(&e).expect("chain carries its own range");
    assert_eq!(text(src, whole), "a or b or 99");
    let Expr::Infix(root) = &e else {
        panic!("expected a left-associative chain, got {e:?}");
    };
    let inner = expr_span(&root.lhs).expect("the left spine is an infix too");
    // The stamped range is the CST node's real `text_range()`, which for a
    // non-terminal chain node includes the trailing whitespace trivia before
    // the next operator (brink-syntax-native's `expression_bp` runs
    // `skip_ws()` while the checkpoint-wrapped node is still open). That
    // trivia is part of the provenance on purpose — it must stay exact for
    // resolver round-trip and LIR/analyzer key agreement — so trim only in
    // the assertion, not the stamped range itself.
    assert_eq!(text(src, inner).trim_end(), "a or b");
    assert_ne!(inner, whole, "root and spine must be separately keyable");
}

/// The trailing literal itself is still span-less — #1517 gave infix
/// nodes provenance, not the scalar literal variants. It no longer
/// matters for keying, because nothing keys a bare literal.
#[test]
fn a_trailing_scalar_literal_still_carries_no_span_of_its_own() {
    let src = "flow main() {\n  {a or b or 99}\n  -> END\n}\n";
    let e = first_logic_expr(src);
    let Expr::Infix(root) = &e else {
        panic!("expected a left-associative chain, got {e:?}");
    };
    assert_eq!(expr_span(&root.rhs), None);
}

#[test]
fn a_call_spans_its_callee_and_arguments() {
    let src = "flow main() {\n  {f(a, b)}\n  -> END\n}\n";
    let e = first_logic_expr(src);
    let span = expr_span(&e).expect("call has a callee range");
    assert_eq!(text(src, span), "f(a, b");
}

/// Before #1517 this subtree had no span at all (neither operand is
/// ranged, and the infix node had nothing of its own), so it could not
/// be keyed. The infix node's own provenance now keys it.
#[test]
fn an_all_literal_infix_is_keyed_by_the_operation_itself() {
    let src = "flow main() {\n  {5 or 9}\n  -> END\n}\n";
    let e = first_logic_expr(src);
    let span = expr_span(&e).expect("the operation carries its own range");
    assert_eq!(text(src, span), "5 or 9");
}
