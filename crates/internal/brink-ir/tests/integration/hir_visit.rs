//! `hir::visit`: what a walk over a lowered file visits.

use brink_ir::hir::visit::{ContentContext, HirVisitor, visit, visit_with_decl_initializers};
use brink_ir::{
    Block, ConstDecl, Content, Expr, FileId, HirFile, Knot, LambdaExpr, Sequence, Stitch, Stmt,
    VarDecl,
};
use brink_syntax::parse;
use rowan::TextRange;

#[derive(Default)]
struct Counts {
    knots: usize,
    stitches: usize,
    enter_block: usize,
    exit_block: usize,
    stmts: usize,
    content: usize,
    exprs: usize,
    sequences: usize,
    enter_lambda: usize,
    exit_lambda: usize,
    visit_exprs: bool,
}

impl HirVisitor for Counts {
    fn enter_knot(&mut self, _: &Knot) {
        self.knots += 1;
    }
    fn enter_stitch(&mut self, _: &Stitch) {
        self.stitches += 1;
    }
    fn enter_lambda(&mut self, _: &LambdaExpr) {
        self.enter_lambda += 1;
    }
    fn exit_lambda(&mut self, _: &LambdaExpr) {
        self.exit_lambda += 1;
    }
    fn enter_block(&mut self, _: &Block) {
        self.enter_block += 1;
    }
    fn exit_block(&mut self, _: &Block) {
        self.exit_block += 1;
    }
    fn enter_stmt(&mut self, _: &Stmt) {
        self.stmts += 1;
    }
    fn enter_content(&mut self, _: &Content, _: ContentContext) {
        self.content += 1;
    }
    fn enter_expr(&mut self, _: &Expr) {
        self.exprs += 1;
    }
    fn enter_sequence(&mut self, _: &Sequence) {
        self.sequences += 1;
    }
    fn visit_exprs(&self) -> bool {
        self.visit_exprs
    }
}

fn lower_src(src: &str) -> HirFile {
    let parsed = parse(src);
    let tree = parsed.tree();
    let (hir, _, _) = brink_frontend_ink::lower(FileId(0), &tree);
    hir
}

#[test]
fn visits_structure_and_balances_enter_exit() {
    let hir = lower_src("Hello {name}\n=== greet ===\n= again\n+ [pick] -> greet\n");
    let mut c = Counts {
        visit_exprs: true,
        ..Default::default()
    };
    visit(&hir, &mut c);

    assert_eq!(c.knots, 1, "one knot");
    assert_eq!(c.stitches, 1, "one stitch");
    assert_eq!(c.enter_block, c.exit_block, "enter/exit block balanced");
    // root content + greet body + again body + choice body + continuation.
    assert!(c.enter_block >= 3, "several blocks: {}", c.enter_block);
    assert!(c.content >= 1, "at least the greeting content");
    assert!(c.exprs >= 1, "the {{name}} interpolation is an expr");
}

#[test]
fn expr_descent_is_gated_off_by_default() {
    let hir = lower_src("Hello {name}\n");
    let mut c = Counts::default(); // visit_exprs = false
    visit(&hir, &mut c);

    assert_eq!(c.exprs, 0, "no expression hooks when visit_exprs is false");
    assert!(c.content >= 1, "content is still visited");
}

/// Issue #1571: `visit` never reaches a `VAR`/`CONST` initializer, even
/// though `symbols::project_manifest` walks exactly those expressions and
/// records references from them — so a `ResolvedRef` produced inside one
/// has no HIR path a `visit`-driven consumer can find.
#[test]
fn decl_initializers_are_reached_only_by_the_dedicated_entry_point() {
    let hir = lower_src("VAR c = Colors.Red\nCONST k = Other.Thing\n");

    let mut plain = Counts {
        visit_exprs: true,
        ..Default::default()
    };
    visit(&hir, &mut plain);
    assert_eq!(
        plain.exprs, 0,
        "`visit` walks the block tree only — no declaration initializers"
    );

    let mut with_decls = Counts {
        visit_exprs: true,
        ..Default::default()
    };
    visit_with_decl_initializers(&hir, &mut with_decls);
    assert_eq!(
        with_decls.exprs, 2,
        "both the VAR and the CONST initializer expressions are visited"
    );
}

#[test]
fn decl_initializer_walk_still_covers_everything_visit_covers() {
    let src = "Hello {name}\n=== greet ===\n= again\n+ [pick] -> greet\n";
    let hir = lower_src(src);

    let mut plain = Counts {
        visit_exprs: true,
        ..Default::default()
    };
    visit(&hir, &mut plain);
    let mut with_decls = Counts {
        visit_exprs: true,
        ..Default::default()
    };
    visit_with_decl_initializers(&hir, &mut with_decls);

    // No declarations in this fixture, so the two walks must agree exactly.
    assert_eq!(plain.knots, with_decls.knots);
    assert_eq!(plain.stitches, with_decls.stitches);
    assert_eq!(plain.enter_block, with_decls.enter_block);
    assert_eq!(plain.stmts, with_decls.stmts);
    assert_eq!(plain.content, with_decls.content);
    assert_eq!(plain.exprs, with_decls.exprs);
}

/// Issue #1674: [`HirVisitor::enter_sequence`] must fire for a sequence
/// reached either shape it can appear in — a single-line pipe-separated
/// inline sequence (`ContentPart::InlineSequence`, nested inside a
/// content line) and a promoted multiline block sequence
/// (`Stmt::Sequence`) — so a consumer that only implements this one hook
/// sees both without also matching `Stmt::Sequence` in `enter_stmt`.
#[test]
fn enter_sequence_fires_for_inline_and_block_forms() {
    let inline_hir = lower_src("{&a|b}\n");
    let mut inline_counts = Counts::default();
    visit(&inline_hir, &mut inline_counts);
    assert_eq!(
        inline_counts.sequences, 1,
        "inline pipe-separated sequence: {inline_hir:?}"
    );

    let block_hir = lower_src("{&\n- a\n- b\n}\n");
    let mut block_counts = Counts::default();
    visit(&block_hir, &mut block_counts);
    assert_eq!(
        block_counts.sequences, 1,
        "promoted multiline block sequence: {block_hir:?}"
    );
}

/// Test-only probe for
/// [`decl_hooks_reset_a_stateful_visitors_anchor_before_each_initializer`]:
/// records whichever "current anchor" was live at each expression it
/// visits, mimicking the shape a real stateful pass (`coalesce`'s
/// `CoalesceVisitor::fallback`, e.g.) keeps.
struct Probe {
    anchor: TextRange,
    anchors_at_expr: Vec<TextRange>,
}
impl HirVisitor for Probe {
    fn visit_exprs(&self) -> bool {
        true
    }
    fn enter_knot(&mut self, knot: &Knot) {
        self.anchor = knot.ptr.text_range();
    }
    fn enter_var_decl(&mut self, var: &VarDecl) {
        self.anchor = var.ptr.text_range();
    }
    fn enter_const_decl(&mut self, konst: &ConstDecl) {
        self.anchor = konst.ptr.text_range();
    }
    fn enter_expr(&mut self, _expr: &Expr) {
        self.anchors_at_expr.push(self.anchor);
    }
}

/// Issue #2098: [`HirVisitor::enter_var_decl`]/[`HirVisitor::enter_const_decl`]
/// are what let a stateful visitor (one that tracks "what's the nearest
/// diagnostic anchor" or "what are the enclosing def's locals") reset
/// that state before a declaration's own initializer arrives, instead of
/// inheriting whatever the *last* knot/stitch the walk visited left
/// behind. This is the structural property the whole hand-rolled
/// decl-initializer-walk family exists to get "for free": a visitor
/// that implements these two hooks needs no second, hand-written walk
/// of `hir.variables`/`hir.constants` at all — [`visit_with_decl_initializers`]
/// drives it through the exact same `enter_expr` path the block tree
/// uses, correctly reset every time.
#[test]
fn decl_hooks_reset_a_stateful_visitors_anchor_before_each_initializer() {
    // The knot comes *before* the declarations in source, so
    // `visit_with_decl_initializers`'s walk (knots/stitches, then
    // decls) visits it first — if `enter_var_decl`/`enter_const_decl`
    // didn't fire, the anchor recorded for `VAR c`/`CONST d`'s own
    // initializer would wrongly still be the knot's.
    let hir = lower_src("=== greet ===\nHello\n\nVAR c = 1\nCONST d = 2\n");
    assert_eq!(hir.variables.len(), 1);
    assert_eq!(hir.constants.len(), 1);

    let mut p = Probe {
        anchor: TextRange::new(0.into(), 0.into()),
        anchors_at_expr: Vec::new(),
    };
    visit_with_decl_initializers(&hir, &mut p);

    assert_eq!(
        p.anchors_at_expr.len(),
        2,
        "the VAR value `1` and the CONST value `2`, no more: {:?}",
        p.anchors_at_expr
    );
    let knot_range = hir.knots[0].ptr.text_range();
    assert_ne!(
        p.anchors_at_expr[0], knot_range,
        "the VAR initializer must not see the knot's leftover anchor"
    );
    assert_eq!(p.anchors_at_expr[0], hir.variables[0].ptr.text_range());
    assert_ne!(
        p.anchors_at_expr[1], knot_range,
        "the CONST initializer must not see the knot's leftover anchor"
    );
    assert_eq!(p.anchors_at_expr[1], hir.constants[0].ptr.text_range());
}

/// Issue #2773: [`HirVisitor::enter_lambda`]/[`HirVisitor::exit_lambda`]
/// fire around **both** lambda body shapes, and nest correctly for a
/// lambda literal inside another lambda's own body. Lambdas are a
/// native-surface-only construct (`brink-syntax`, the ink-compat
/// surface, has no lambda literal), hence `brink_syntax_native::parse` +
/// `brink_frontend_native::lower` rather than this module's own `lower_src`.
#[test]
fn enter_exit_lambda_fire_around_both_body_shapes_and_nest_correctly() {
    let parsed = brink_syntax_native::parse(
        "fn f() {\n  let a = |x: int| x + 1;\n  let b = |y: int| {\n    let g = |z: int| z;\n    g(y)\n  };\n}\n",
    );
    assert!(parsed.errors().is_empty(), "{:?}", parsed.errors());
    let (hir, _manifest, _diag) = brink_frontend_native::lower(FileId(0), &parsed.tree());

    let mut c = Counts {
        visit_exprs: true,
        ..Default::default()
    };
    visit(&hir, &mut c);

    // Three lambda literals total: the expr-body `|x: int| x + 1`, the
    // block-body `|y: int| { ... }`, and the block-body's own nested
    // `|z: int| z`.
    assert_eq!(c.enter_lambda, 3, "expr-body + block-body + nested");
    assert_eq!(c.enter_lambda, c.exit_lambda, "enter/exit balanced");
}
