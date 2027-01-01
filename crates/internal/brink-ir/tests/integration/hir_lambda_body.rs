//! `LambdaBody::value_exprs` and `all_exprs`.

use brink_ir::{Expr, FileId, LambdaBody};
/// The lambda in `src`'s first `var` initializer. Lambdas exist only on
/// the native surface, so this goes through `lower_native`.
fn lambda_body_of(src: &str) -> LambdaBody {
    let parsed = brink_syntax_native::parse(src);
    assert!(parsed.errors().is_empty(), "{:?}", parsed.errors());
    let tree = parsed.tree();
    let (hir, _manifest, _diag) = brink_frontend_native::lower(FileId(0), &tree);
    let Expr::Lambda(l) = &hir.variables[0].value else {
        unreachable!("fixture's initializer is a lambda: {:?}", hir.variables[0]);
    };
    l.body.clone()
}

#[test]
fn a_single_expression_body_yields_the_same_one_expression_either_way() {
    let body = lambda_body_of("var f = |x| x + 1\n");
    assert_eq!(body.value_exprs().len(), 1);
    assert_eq!(body.all_exprs().len(), 1);
}

/// The #1749/#1764 shape: `value_exprs` sees only the tail; `all_exprs`
/// sees the statements too, statements first and the tail last.
#[test]
fn a_braced_body_hides_its_statements_from_value_exprs_but_not_all_exprs() {
    let body = lambda_body_of("var f = ||: int {\n  let a = 1;\n  let b = 2;\n  3\n};\n");
    assert_eq!(body.value_exprs().len(), 1, "just the `3` tail");
    let all = body.all_exprs();
    assert_eq!(all.len(), 3, "{all:?}");
    assert_eq!(all[2], &Expr::Int(3), "the tail comes last: {all:?}");
}

/// A statement-terminated body has no value expression at all, so
/// `value_exprs` is empty — the worst case for a walker that stops there.
#[test]
fn a_statement_terminated_body_yields_nothing_from_value_exprs() {
    let body = lambda_body_of("var f = ||: int {\n  return 7;\n};\n");
    assert!(body.value_exprs().is_empty(), "{:?}", body.value_exprs());
    assert_eq!(body.all_exprs().len(), 1, "the `return`'s operand");
}

/// Nested statement bodies are flattened too — `walk_block_stmt`'s own
/// recursion, which is what makes this safe to hand an expression walker.
#[test]
fn nested_statement_bodies_are_flattened() {
    let body = lambda_body_of(
        "var f = ||: int {\n  if 1 == 1 {\n    let a = 2;\n  } else {\n    let b = 3;\n  }\n  4\n};\n",
    );
    let all = body.all_exprs();
    // the `if` condition, the two branch initializers, and the tail.
    assert_eq!(all.len(), 4, "{all:?}");
}
