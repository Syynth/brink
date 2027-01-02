//! Shared read-only traversal of the HIR block tree.
//!
//! Historically the block-tree descent (blocks → statements → choice sets /
//! conditionals / sequences → content → expressions) was re-implemented in each
//! IDE query (`story_graph`, `line_context`, `folding`) and analyzer pass
//! (`validate`, `external_check`). This module is the single canonical walk
//! those consumers share, so the recursion — and, crucially, *which* nesting
//! sites get descended — lives in exactly one place. See issue #457.
//!
//! ## Model: dumb walker + stateful visitor
//!
//! The walk itself is fixed and stateless; each [`HirVisitor`] keeps whatever
//! state it needs (depth, weave position, an accumulator) in its own fields and
//! updates it inside its `enter_*` / `exit_*` handlers. All trait methods
//! default to no-ops, so a visitor implements only the hooks it cares about.
//!
//! ## Scope
//!
//! The traversal covers the block tree reachable from [`HirFile::root_content`]
//! and each knot / stitch body, plus [`HirVisitor::enter_knot`] /
//! [`HirVisitor::enter_stitch`] structural hooks. It deliberately does **not**
//! visit:
//! - the flat file-level declaration vecs (`variables`, `constants`, `lists`,
//!   `externals`, `includes`) — these are flat, non-recursive, and iterated
//!   directly by callers that need them. A `VAR`/`CONST` initializer is an
//!   *expression*, though, and one that
//!   [`crate::symbols::project_manifest`] does record references from — a
//!   consumer that needs those expressions too drives
//!   [`visit_with_decl_initializers`] instead of [`visit`] (issue #1571).
//!   A stateful visitor that needs to reset per-decl state (a diagnostic
//!   anchor, "no enclosing knot/stitch locals here") implements
//!   [`HirVisitor::enter_var_decl`]/[`HirVisitor::enter_const_decl`], which
//!   fire immediately before each initializer's own expression tree (issue
//!   #2098: this is what lets a pass built on `HirVisitor` get decl-
//!   initializer coverage *by construction*, rather than hand-rolling a
//!   second, parallel walk of the same shape it would otherwise have to
//!   remember to keep in sync forever);
//! - knot / stitch names and params beyond exposing the `Knot` / `Stitch` node
//!   to the hooks;
//! - **tag contents** — neither `Content.tags` nor `Choice.tags` are descended,
//!   so inline expressions/conditionals inside a tag (`# {score(x)}`) are not
//!   visited. `enter_content` exposes a `Content` node's own `tags` for a
//!   visitor to inspect, but choice tags are reachable only via `enter_choice`.
//!   This mirrors every pre-existing HIR walk (all skipped tags); it is a known
//!   coverage gap, not a behavior change.
//!
//! Expression descent is opt-in ([`HirVisitor::visit_exprs`]): structural
//! walkers that never look at expressions pay nothing for the expression tree.

use crate::Provenance;

use super::types::{
    Assignment, Block, BlockStmt, Choice, ChoiceSet, CondKind, Conditional, ConstDecl, Content,
    ContentPart, DivertTarget, ElseBranch, Expr, ForStmt, HirFile, IfStmt, Knot, LambdaBody,
    LambdaExpr, LogicBlock, Return, Sequence, Stitch, Stmt, StringPart, TempDecl, VarDecl,
    WhileStmt,
};

/// Where a visited [`Content`] sits in the tree.
///
/// Some consumers are position-sensitive — e.g. folding processes the content
/// of a statement body but deliberately not a choice's inline text (`* [a
/// {x|y} b]`), so it can discriminate on this rather than re-deriving structure.
/// This describes the content's *immediate* position; a consumer that needs a
/// transitive notion ("anywhere inside choice inline text") must track it via
/// its own state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContentContext {
    /// A `Stmt::Content` line within a block body.
    Body,
    /// A choice's text before `[` (appears in the choice list and the output).
    ChoiceStart,
    /// A choice's text inside `[...]` (appears only in the choice list).
    ChoiceBracket,
    /// A choice's text after `]` (appears only after selection).
    ChoiceInner,
}

/// Read-only visitor over the HIR block tree.
///
/// Every method defaults to a no-op; implement only the hooks you need and keep
/// per-traversal state on the implementor. `enter_*` fires before a node's
/// children are visited, `exit_*` after — so a container's full source extent
/// (the union of its children's ranges) can be folded up in `exit_block`.
pub trait HirVisitor {
    /// A knot is about to be walked (its body follows). Fires before any of the
    /// knot's stitches.
    fn enter_knot(&mut self, _knot: &Knot) {}
    /// A knot and all its stitches have been walked.
    fn exit_knot(&mut self, _knot: &Knot) {}
    /// A stitch is about to be walked (its body follows).
    fn enter_stitch(&mut self, _stitch: &Stitch) {}
    /// A stitch has been walked.
    fn exit_stitch(&mut self, _stitch: &Stitch) {}

    /// A choice is about to be walked — its condition, inline content, and body
    /// follow, before the enclosing choice set's gather continuation. Paired
    /// with [`HirVisitor::exit_choice`]; consumers needing "am I inside a
    /// choice" track a depth counter across the two.
    fn enter_choice(&mut self, _choice: &Choice) {}
    /// A choice and its body have been walked (before the continuation).
    fn exit_choice(&mut self, _choice: &Choice) {}

    /// A block is about to be walked (its statements follow).
    fn enter_block(&mut self, _block: &Block) {}
    /// A block and all its statements have been walked.
    fn exit_block(&mut self, _block: &Block) {}

    /// A statement is about to be walked (its children follow).
    fn enter_stmt(&mut self, _stmt: &Stmt) {}
    /// A statement and all its children have been walked.
    fn exit_stmt(&mut self, _stmt: &Stmt) {}
    /// A `temp`/`let` is about to be walked, in the weave or in a block.
    /// `enter_stmt` only sees the ones in the weave.
    fn enter_temp_decl(&mut self, _temp: &TempDecl) {}
    /// An assignment is about to be walked, in the weave or in a block.
    fn enter_assignment(&mut self, _assignment: &Assignment) {}
    /// A `return` is about to be walked, in the weave, in a block or in a lambda.
    fn enter_return(&mut self, _ret: &Return) {}
    /// A `while` or `for` loop at `_ptr` is about to be walked.
    fn enter_loop(&mut self, _ptr: Provenance) {}
    /// The loop at `_ptr` has been walked.
    fn exit_loop(&mut self, _ptr: Provenance) {}
    /// A `break` or `continue`.
    fn visit_loop_exit(&mut self, _ptr: Provenance) {}

    /// A content line is about to be walked. `ctx` gives its immediate position
    /// (body vs a choice's inline slots). The full [`Content`] (including its
    /// `tags`) is exposed; the walker does not descend into tags itself.
    fn enter_content(&mut self, _content: &Content, _ctx: ContentContext) {}

    /// A [`Sequence`] node is about to be walked (its branch bodies follow).
    /// Fires for **both** shapes a sequence can appear in — a block-level
    /// `Stmt::Sequence` (a promoted multiline `{&\n- a\n- b\n}` block) and a
    /// `ContentPart::InlineSequence` nested inside a content line's text
    /// (`{&a|b}`) — one hook so a consumer that only cares about the
    /// `Sequence` node itself (its `kind`/branch count/`container_id`)
    /// doesn't have to match both `Stmt::Sequence` in `enter_stmt` and
    /// `ContentPart::InlineSequence` inside its own `enter_content` descent
    /// (issue #1674).
    fn enter_sequence(&mut self, _seq: &Sequence) {}

    /// An expression node, in descent order — only called when
    /// [`HirVisitor::visit_exprs`] returns `true`.
    fn enter_expr(&mut self, _expr: &Expr) {}

    /// The target of a divert, tunnel call or thread start. Its arguments
    /// follow through [`HirVisitor::enter_expr`].
    fn enter_divert_target(&mut self, _target: &DivertTarget) {}

    /// A lambda literal's own body is about to be walked — fires
    /// immediately after `enter_expr` sees the [`Expr::Lambda`] node itself
    /// and before any of its params/body descend, for **both**
    /// [`LambdaBody::Expr`] and [`LambdaBody::Block`] (a bare-expression
    /// body's own params can shadow just as a block body's can). Paired
    /// with [`HirVisitor::exit_lambda`], fired right after the body finishes
    /// — nested lambdas nest correctly by construction, since both hooks
    /// fire from the same recursive call frame around the body descent.
    ///
    /// Issue #2773: this is the walker's half of the shared lambda-frame
    /// contract — a lambda's own param row (and, for a block body, whatever
    /// `TempDecl`/`for`/`if`/`while` `as` binding its statements introduce)
    /// is a fresh scope that can shadow a same-named outer local of a
    /// *different* type. Before this pair of hooks existed, every
    /// `HirVisitor` consumer that reads a bare-name-keyed locals map (e.g.
    /// `BodyTypes::locals`) from `enter_expr` inherited that shadowing
    /// hazard automatically the moment [`walk_expr`]'s existing `Expr::Lambda`
    /// descent (issue #1685) reached an expression inside the lambda body —
    /// with no signal from the walker that a new scope had opened. A
    /// stateful visitor that needs to prune those names out of its own
    /// locals map for the lambda body's duration implements both hooks and
    /// composes with `brink-analyzer`'s shared
    /// `structs::pruned_locals_for_lambda` helper; a visitor with no such
    /// state (most of them) never needs to implement either.
    fn enter_lambda(&mut self, _lambda: &LambdaExpr) {}

    /// [`HirVisitor::enter_lambda`]'s pair — the lambda's body (and any
    /// scope a stateful visitor pushed for it) has been fully walked.
    fn exit_lambda(&mut self, _lambda: &LambdaExpr) {}

    /// A file-level `VAR` declaration's initializer is about to be walked —
    /// fires immediately before [`visit_with_decl_initializers`] hands its
    /// value expression to [`HirVisitor::enter_expr`]. Only
    /// [`visit_with_decl_initializers`] calls this; [`visit`] never reaches a
    /// declaration at all (see its module doc).
    ///
    /// A stateful visitor that tracks "am I inside a knot/stitch" (a
    /// diagnostic-anchor fallback, an enclosing def's finalized locals, …)
    /// needs this hook to reset that state to its file-scope value before the
    /// initializer's expressions arrive — otherwise the walk's stateful
    /// hooks would see whatever the *last* knot/stitch visited left behind,
    /// not "there is no enclosing def here." A visitor with no such state
    /// (most of them) never needs to implement this at all.
    fn enter_var_decl(&mut self, _var: &VarDecl) {}

    /// [`HirVisitor::enter_var_decl`]'s `CONST` twin.
    fn enter_const_decl(&mut self, _const: &ConstDecl) {}

    /// Opt in to expression-tree descent. Defaults to `false` so structural
    /// walkers skip expressions entirely.
    fn visit_exprs(&self) -> bool {
        false
    }
}

/// Walk a whole file: top-level content, then each knot body and, within it,
/// each stitch body.
pub fn visit(hir: &HirFile, v: &mut impl HirVisitor) {
    walk_block(&hir.root_content, v);
    for knot in &hir.knots {
        v.enter_knot(knot);
        walk_block(&knot.body, v);
        for stitch in &knot.stitches {
            v.enter_stitch(stitch);
            walk_block(&stitch.body, v);
            v.exit_stitch(stitch);
        }
        v.exit_knot(knot);
    }
}

/// Walk everything [`visit`] walks, **plus** the initializer expression of
/// every file-level `VAR` / `CONST` declaration (issue #1571).
///
/// [`visit`] covers the block tree only (see the module doc's Scope section),
/// so a visitor driven by it never sees `VAR n = p.x.y`'s initializer. But
/// [`crate::symbols::project_manifest`] *does* walk those initializers and
/// records an `UnresolvedRef` for each path in them, which the analyzer then
/// resolves into a `ResolvedRef` at the path's whole-path range. Any consumer
/// that maps a `ResolvedRef` back onto the HIR path it came from — `brink-ide`'s
/// rename / find-references segment narrowing — must therefore walk with this
/// entry point, or every reference written inside a declaration initializer
/// silently misses the mapping and is handled as if it had no HIR path at all.
///
/// Deliberately a second entry point rather than folded into [`visit`]: the
/// existing structural consumers (folding, story graph, `validate`,
/// `external_check`) are block-tree walkers by contract, and an initializer
/// expression is not part of the block tree — widening [`visit`] itself would
/// silently change what every one of them sees.
pub fn visit_with_decl_initializers(hir: &HirFile, v: &mut impl HirVisitor) {
    visit(hir, v);
    for var in &hir.variables {
        v.enter_var_decl(var);
        walk_expr(&var.value, v);
    }
    for konst in &hir.constants {
        v.enter_const_decl(konst);
        walk_expr(&konst.value, v);
    }
}

/// Walk a single block and its statements. Exposed so a visitor can be driven
/// over a sub-tree directly; content is reported with [`ContentContext::Body`].
pub fn walk_block(block: &Block, v: &mut impl HirVisitor) {
    walk_block_ctx(block, ContentContext::Body, v);
}

/// Walk a block, reporting its content (and any content nested inside inline
/// conditionals/sequences) with `ctx`. `ctx` is a choice slot only when the
/// block is (transitively) inside a choice's start/bracket/inner text; it is
/// reset to [`ContentContext::Body`] at a choice's own body and the gather
/// continuation, so the position is *transitive*, not just immediate.
fn walk_block_ctx(block: &Block, ctx: ContentContext, v: &mut impl HirVisitor) {
    v.enter_block(block);
    for stmt in &block.stmts {
        walk_stmt(stmt, ctx, v);
    }
    v.exit_block(block);
}

fn walk_stmt(stmt: &Stmt, ctx: ContentContext, v: &mut impl HirVisitor) {
    v.enter_stmt(stmt);
    match stmt {
        Stmt::Content(c) => walk_content(c, ctx, v),
        Stmt::Divert(d) => walk_target(&d.target, v),
        Stmt::TunnelCall(t) => {
            for target in &t.targets {
                walk_target(target, v);
            }
        }
        Stmt::ThreadStart(t) => walk_target(&t.target, v),
        Stmt::TempDecl(t) => {
            v.enter_temp_decl(t);
            if let Some(e) = &t.value {
                walk_expr(e, v);
            }
        }
        Stmt::Assignment(a) => {
            v.enter_assignment(a);
            walk_expr(&a.target, v);
            walk_expr(&a.value, v);
        }
        Stmt::Return(r) => {
            v.enter_return(r);
            if let Some(e) = &r.value {
                walk_expr(e, v);
            }
            for e in &r.onwards_args {
                walk_expr(e, v);
            }
        }
        Stmt::ChoiceSet(cs) => walk_choice_set(cs, v),
        Stmt::LabeledBlock(b) => walk_block_ctx(b, ctx, v),
        Stmt::Conditional(c) => walk_conditional(c, ctx, v),
        Stmt::Sequence(s) => walk_sequence(s, ctx, v),
        Stmt::ExprStmt(e) | Stmt::AttachElement(e) => walk_expr(e, v),
        Stmt::EndOfLine | Stmt::EndElementRun | Stmt::Include(_) => {}
        Stmt::LogicBlock(lb) => walk_logic_block(lb, v),
        Stmt::Await(a) => {
            if let Some(e) = &a.condition {
                walk_expr(e, v);
            }
        }
    }
    v.exit_stmt(stmt);
}

// ─── T1b `~ { … }` blocks ────────────────────────────────────────────
//
// `BlockStmt` is a closed set with no weave variant, so this sub-walk never
// calls back into `walk_stmt`/`walk_content`/`enter_choice` etc. — only
// expressions and nested block statements.

fn walk_logic_block(lb: &LogicBlock, v: &mut impl HirVisitor) {
    for bs in &lb.stmts {
        walk_block_stmt(bs, v);
    }
}

fn walk_block_stmt(bs: &BlockStmt, v: &mut impl HirVisitor) {
    match bs {
        BlockStmt::TempDecl(t) => {
            v.enter_temp_decl(t);
            if let Some(e) = &t.value {
                walk_expr(e, v);
            }
        }
        BlockStmt::Assignment(a) => {
            v.enter_assignment(a);
            walk_expr(&a.target, v);
            walk_expr(&a.value, v);
        }
        BlockStmt::Return(r) => {
            v.enter_return(r);
            if let Some(e) = &r.value {
                walk_expr(e, v);
            }
            for e in &r.onwards_args {
                walk_expr(e, v);
            }
        }
        BlockStmt::If(i) => walk_if_stmt(i, v),
        BlockStmt::While(w) => walk_while_stmt(w, v),
        BlockStmt::For(f) => walk_for_stmt(f, v),
        BlockStmt::Break(ptr) | BlockStmt::Continue(ptr) => v.visit_loop_exit(*ptr),
        BlockStmt::ExprStmt(e) => walk_expr(e, v),
        BlockStmt::Await(a) => {
            if let Some(e) = &a.condition {
                walk_expr(e, v);
            }
        }
    }
}

fn walk_if_stmt(i: &IfStmt, v: &mut impl HirVisitor) {
    walk_expr(&i.condition, v);
    for s in &i.body {
        walk_block_stmt(s, v);
    }
    match &i.else_branch {
        Some(ElseBranch::ElseIf(inner)) => walk_if_stmt(inner, v),
        Some(ElseBranch::Else(stmts)) => {
            for s in stmts {
                walk_block_stmt(s, v);
            }
        }
        None => {}
    }
}

fn walk_while_stmt(w: &WhileStmt, v: &mut impl HirVisitor) {
    v.enter_loop(w.ptr);
    walk_expr(&w.condition, v);
    for s in &w.body {
        walk_block_stmt(s, v);
    }
    v.exit_loop(w.ptr);
}

fn walk_for_stmt(f: &ForStmt, v: &mut impl HirVisitor) {
    v.enter_loop(f.ptr);
    walk_expr(&f.iterable, v);
    for s in &f.body {
        walk_block_stmt(s, v);
    }
    v.exit_loop(f.ptr);
}

fn walk_target(target: &DivertTarget, v: &mut impl HirVisitor) {
    v.enter_divert_target(target);
    for e in &target.args {
        walk_expr(e, v);
    }
}

fn walk_content(content: &Content, ctx: ContentContext, v: &mut impl HirVisitor) {
    v.enter_content(content, ctx);
    for part in &content.parts {
        walk_content_part(part, ctx, v);
    }
}

/// One [`ContentPart`], dispatched the same way regardless of whether it
/// sits directly in a [`Content`]'s own `parts` or nested inside a
/// [`ContentPart::Span`]'s `children` — a span is presentational (§4.3);
/// it must never become a blind spot for reference-tracking visitors
/// (rename, unused-variable, the symbol index) just because a word inside
/// it happens to be bolded.
pub(crate) fn walk_content_part(part: &ContentPart, ctx: ContentContext, v: &mut impl HirVisitor) {
    match part {
        ContentPart::Interpolation(e) => walk_expr(e, v),
        // Content nested inside an inline conditional/sequence keeps the
        // enclosing `ctx` — so a choice slot's position stays transitive.
        ContentPart::InlineConditional(c) => walk_conditional(c, ctx, v),
        ContentPart::InlineSequence(s) => walk_sequence(s, ctx, v),
        ContentPart::Span(span) => {
            for child in &span.children {
                walk_content_part(child, ctx, v);
            }
        }
        ContentPart::Text(_) | ContentPart::Glue | ContentPart::Spring => {}
    }
}

fn walk_choice_set(cs: &ChoiceSet, v: &mut impl HirVisitor) {
    for choice in &cs.choices {
        v.enter_choice(choice);
        if let Some(e) = &choice.condition {
            walk_expr(e, v);
        }
        if let Some(c) = &choice.start_content {
            walk_content(c, ContentContext::ChoiceStart, v);
        }
        if let Some(c) = &choice.bracket_content {
            walk_content(c, ContentContext::ChoiceBracket, v);
        }
        if let Some(c) = &choice.inner_content {
            walk_content(c, ContentContext::ChoiceInner, v);
        }
        // A choice's body is the selected content — not inline choice text —
        // so it (and its continuation below) resets to Body.
        walk_block_ctx(&choice.body, ContentContext::Body, v);
        v.exit_choice(choice);
    }
    walk_block_ctx(&cs.continuation, ContentContext::Body, v);
}

fn walk_conditional(cond: &Conditional, ctx: ContentContext, v: &mut impl HirVisitor) {
    if let CondKind::Switch(e) = &cond.kind {
        walk_expr(e, v);
    }
    for branch in &cond.branches {
        if let Some(e) = &branch.condition {
            walk_expr(e, v);
        }
        walk_block_ctx(&branch.body, ctx, v);
    }
}

fn walk_sequence(seq: &Sequence, ctx: ContentContext, v: &mut impl HirVisitor) {
    v.enter_sequence(seq);
    for branch in &seq.branches {
        walk_block_ctx(&branch.body, ctx, v);
    }
}

/// Walk an expression and everything in it, if `v` visits expressions at all.
pub fn walk_expr(expr: &Expr, v: &mut impl HirVisitor) {
    if !v.visit_exprs() {
        return;
    }
    v.enter_expr(expr);
    match expr {
        Expr::Call(_path, args) => {
            for arg in args {
                walk_expr(arg, v);
            }
        }
        Expr::Prefix(_, inner) | Expr::Postfix(inner, _) => walk_expr(inner, v),
        Expr::Infix(ie) => {
            walk_expr(&ie.lhs, v);
            walk_expr(&ie.rhs, v);
        }
        Expr::String(s) => {
            for part in &s.parts {
                if let StringPart::Interpolation(e) = part {
                    walk_expr(e, v);
                }
            }
        }
        Expr::Int(_)
        | Expr::Float(_)
        | Expr::Bool(_)
        | Expr::Null
        | Expr::Path(_)
        | Expr::DivertTarget(_)
        | Expr::ListLiteral(_) => {}
        Expr::ArrayLiteral(a) => {
            for e in &a.elements {
                walk_expr(e, v);
            }
        }
        Expr::MapLiteral(m) => {
            for (k, val) in &m.entries {
                walk_expr(k, v);
                walk_expr(val, v);
            }
        }
        Expr::Index(idx) => {
            walk_expr(&idx.base, v);
            walk_expr(&idx.index, v);
        }
        Expr::StructLiteral(sl) => {
            for (_name, val) in &sl.fields {
                walk_expr(val, v);
            }
        }
        Expr::FieldAccess(fa) => {
            walk_expr(&fa.base, v);
        }
        // T1c `#fn(target, args…)`: the target is a static `Path` field
        // (not an `Expr` child, same as `Call`'s path); only the bound
        // arguments descend.
        Expr::FnLiteral(fl) => {
            for arg in &fl.args {
                walk_expr(arg, v);
            }
        }
        // T1e `ref lvalue-path`: only the operand descends.
        Expr::RefArg(ra) => walk_expr(&ra.operand, v),
        // A lambda's body (issue #1685): its expressions are part of this
        // tree — a consumer counting references or collecting spans must
        // see `|g| g.awake`'s `g.awake`, and a braced body's statements are
        // walked with the same `walk_block_stmt` any code-ground block
        // uses. Params/return annotation are declaration data, not `Expr`
        // children, so they do not descend (same shape as `FnLiteral`'s
        // static target).
        //
        // For a lambda in a VAR/CONST initializer specifically, this
        // position **used to be** a hard `E083`
        // (`lir::lower::decls::is_const_foldable_decl_default` rejected
        // every `Expr::Lambda` default) — issue #1774 (RULED 2026-08-01)
        // lifted exactly that gate, so a decl-default lambda's chain now
        // really does reach `CoalesceLookup` in LIR lowering (via
        // `GlobalLambdaCtx::tables`, threaded from the real
        // `coalesce_types_query` in production — the #1774 review's own
        // finding was that this table used to be hard-coded empty for that
        // one caller regardless).
        Expr::Lambda(l) => {
            // Issue #2773: bracket the body descent with the shared
            // lambda-frame hooks — see [`HirVisitor::enter_lambda`]'s own
            // doc for why this pair exists and what it fixes.
            v.enter_lambda(l);
            match &l.body {
                LambdaBody::Expr(e) => walk_expr(e, v),
                LambdaBody::Block { stmts, tail } => {
                    for bs in stmts {
                        walk_block_stmt(bs, v);
                    }
                    if let Some(t) = tail {
                        walk_expr(t, v);
                    }
                }
            }
            v.exit_lambda(l);
        }
        // NS-A5 `start..end` / `start..=end`: both bounds descend.
        Expr::Range(r) => {
            walk_expr(&r.start, v);
            walk_expr(&r.end, v);
        }
        // Block capture (issue #1839): the captured run is a real part of
        // this tree — a consumer walking references/hover/etc. must see
        // the interior lines a `content`-typed argument holds, exactly as
        // it would if they were still at top-level body position. Reuses
        // `walk_stmt` directly (not `walk_block_ctx`, which also fires
        // `enter_block`/`exit_block` for a real `Block` node this isn't) —
        // `ContentContext::Body` matches every interior line's own
        // top-level position before it was captured.
        Expr::Fragment(stmts) => {
            for s in stmts {
                walk_stmt(s, ContentContext::Body, v);
            }
        }
    }
}
