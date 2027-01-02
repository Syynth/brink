use brink_syntax::SyntaxKind;
use brink_syntax::ast::{self, AstNode};

use brink_ir::Provenance;
use brink_ir::provenance::{KindToken, NodeClass};

use brink_ir::{Block, CondBranch, CondKind, Conditional, DiagnosticCode, Expr, Stmt};

use super::super::block::{lower_branch_body, wrap_content_as_block};
use super::super::context::{LowerScope, LowerSink, Lowered};
use super::super::expr::LowerExpr;
use super::LowerConditional;

// ── ConditionalWithExpr ─────────────────────────────────────────────

impl LowerConditional for ast::ConditionalWithExpr {
    fn lower_conditional(
        &self,
        scope: &LowerScope,
        sink: &mut impl LowerSink,
    ) -> Lowered<Conditional> {
        let ptr = scope.prov(NodeClass::Conditional, self.syntax());
        let range = self.syntax().text_range();
        let condition = self
            .condition()
            .ok_or_else(|| sink.diagnose(range, DiagnosticCode::E020))
            .and_then(|e| e.lower_expr(scope, sink))?;

        Ok(lower_conditional_with_expr(
            self, &condition, ptr, scope, sink,
        ))
    }
}

/// Whether there is nothing between the `|` before `branch` and what follows
/// it, not even a space.
fn is_empty(branch: &brink_syntax::SyntaxNode) -> bool {
    let after = branch
        .ancestors()
        .last()
        .and_then(|root| {
            root.token_at_offset(branch.text_range().end())
                .right_biased()
        })
        .map(|token| token.kind());
    branch.text().is_empty() && after != Some(SyntaxKind::WHITESPACE)
}

/// Unified handler for all `ConditionalWithExpr` shapes: branchless body,
/// inline branches, multiline branches, or bare condition.
fn lower_conditional_with_expr(
    cond: &ast::ConditionalWithExpr,
    condition: &Expr,
    ptr: Provenance,
    scope: &LowerScope,
    sink: &mut impl LowerSink,
) -> Conditional {
    let mut branches = Vec::new();

    // Branchless body: `{x: content}`
    if let Some(body) = cond.branchless_body() {
        return lower_branchless_body(&body, condition, ptr, scope, sink);
    }

    // Inline branches: `{x: a | b}`
    if let Some(inline_branches) = cond.inline_branches() {
        let mut first = true;
        for b in inline_branches.branches() {
            // ink has no branch for the empty half of `{x:a|}`.
            if scope.layout.is_ink() && !first && is_empty(b.syntax()) {
                continue;
            }
            let cond_expr = if first {
                first = false;
                Some(condition.clone())
            } else {
                None
            };
            branches.push(CondBranch {
                ptr: scope.prov(NodeClass::ConditionalBranch, b.syntax()),
                condition: cond_expr,
                binding: None,
                body: wrap_content_as_block(b.syntax(), scope, sink),
                container_id: None,
            });
        }
        return Conditional {
            ptr,
            kind: CondKind::InitialCondition,
            branches,
        };
    }

    // Multiline branches: `{x: - 1: ... - 2: ... }`
    if let Some(ml_branches) = cond.multiline_branches() {
        // `{x:` with an empty then-branch and a lone `- else:` (issue
        // #3510) is an `if` whose true branch is empty, not a switch on `x`
        // with only a default: the then-branch has no node of its own, so
        // the else arm is the only branch the parser saw. ink inserts the
        // empty true branch for exactly this shape; so does this.
        let mut arms = ml_branches.branches();
        if let (Some(only), None) = (arms.next(), arms.next())
            && only.is_else()
        {
            branches.push(CondBranch {
                ptr: implicit_then_arm_span(&ml_branches, &only, scope),
                condition: Some(condition.clone()),
                binding: None,
                body: Block {
                    stmts: vec![Stmt::EndOfLine],
                    ..Block::default()
                },
                container_id: None,
            });
        }

        let implied_then = !branches.is_empty();
        let all_have_conditions = ml_branches
            .branches()
            .all(|b| b.is_else() || b.condition().is_some());

        for b in ml_branches.branches() {
            let cond_expr = if b.is_else() {
                None
            } else {
                b.condition().and_then(|e| e.lower_expr(scope, sink).ok())
            };
            let mut body = b.body().map_or_else(Block::default, |body| {
                lower_branch_body(body.syntax(), scope, sink)
            });
            // Every multi-line arm starts with a newline (issue #3523).
            body.stmts.insert(0, Stmt::EndOfLine);
            branches.push(CondBranch {
                ptr: scope.prov(NodeClass::ConditionalBranch, b.syntax()),
                condition: cond_expr,
                binding: None,
                body,
                container_id: None,
            });
        }

        let kind = if implied_then {
            // The implied arm already holds the condition; the else arm
            // keeps none.
            CondKind::InitialCondition
        } else if all_have_conditions {
            CondKind::Switch(condition.clone())
        } else {
            if let Some(first_no_cond) = branches.iter_mut().find(|b| b.condition.is_none()) {
                first_no_cond.condition = Some(condition.clone());
            }
            CondKind::InitialCondition
        };

        return Conditional {
            ptr,
            kind,
            branches,
        };
    }

    // Fallback: bare condition, no body — no branch node exists at all, so
    // the whole conditional's own span is the narrowest available.
    branches.push(CondBranch {
        ptr,
        condition: Some(condition.clone()),
        binding: None,
        body: Block::default(),
        container_id: None,
    });
    Conditional {
        ptr,
        kind: CondKind::InitialCondition,
        branches,
    }
}

/// `{x: content}` / `{x: content | else_body}` (branchless-body form): the
/// implicit first arm has no dedicated branch node. `ElseBranch` is a
/// *child* of `BranchlessCondBody` (see the parser's
/// `branchless_body_with_else` CST snapshot), so stamping the whole body
/// node — as a prior version of this fix did — would make the first arm's
/// span *contain* the sibling else arm, violating the disjoint-sibling-span
/// invariant every other branch shape upholds. Instead the first arm's span
/// is the union of the body's non-`ElseBranch` children, mirroring the
/// synthetic union-fold `brink_frontend_native::cond::branch_span` already uses for
/// native's pipe-separated inline alternatives; the `else` arm (if any) is
/// still a real `MultilineBranchCond`.
fn lower_branchless_body(
    body: &ast::BranchlessCondBody,
    condition: &Expr,
    ptr: Provenance,
    scope: &LowerScope,
    sink: &mut impl LowerSink,
) -> Conditional {
    use super::super::block::LowerBlock;

    let mut branches = Vec::new();
    let branch_ptr = branchless_first_arm_span(body, scope);
    let block = body.lower_block(scope, sink).unwrap_or_default();
    branches.push(CondBranch {
        ptr: branch_ptr,
        condition: Some(condition.clone()),
        binding: None,
        body: block,
        container_id: None,
    });
    if let Some(else_branch) = body.else_branch()
        && let Some(ml_branch) = else_branch.branch()
    {
        let else_ptr = scope.prov(NodeClass::ConditionalBranch, ml_branch.syntax());
        let mut else_body = ml_branch.body().map_or_else(Block::default, |body| {
            lower_branch_body(body.syntax(), scope, sink)
        });
        // The `- else:` arm starts with a newline like every multi-line arm
        // (issue #3523); the implicit first arm gets its own from
        // `BranchlessCondBody::lower_block`'s first-newline rule.
        else_body.stmts.insert(0, Stmt::EndOfLine);
        branches.push(CondBranch {
            ptr: else_ptr,
            condition: None,
            binding: None,
            body: else_body,
            container_id: None,
        });
    }
    Conditional {
        ptr,
        kind: CondKind::InitialCondition,
        branches,
    }
}

/// The span of the empty then-arm a lone `- else:` implies (issue #3510):
/// from the start of the branch list to the start of the else arm —
/// zero-width when nothing precedes the `- else:`. Synthetic like
/// [`branchless_first_arm_span`]'s, and for the same reason: no node covers
/// an arm the source never wrote. It sits inside the construct and ends
/// where the else arm begins, so the two stay disjoint.
fn implicit_then_arm_span(
    branches: &ast::MultilineBranchesCond,
    else_arm: &ast::MultilineBranchCond,
    scope: &LowerScope,
) -> Provenance {
    let start = branches.syntax().text_range().start();
    let end = else_arm.syntax().text_range().start().max(start);
    Provenance::new(
        scope.file_id,
        rowan::TextRange::new(start, end),
        KindToken::synthetic(NodeClass::ConditionalBranch),
    )
}

/// The branchless-body implicit first arm's own span (issue #404
/// correctness fix): the union of `body`'s children that are not the
/// `- else:` arm. No single live node covers "everything except the else
/// arm", so this is synthetic — it never resolves back to a syntax node
/// (see [`KindToken::SYNTHETIC_RAW`]) — but still carries a real byte range
/// for span-consuming tools (diagnostics, editor folding). Falls back to
/// the whole body's span when there is no non-else content (e.g. a
/// branchless body consisting only of `- else:`).
fn branchless_first_arm_span(body: &ast::BranchlessCondBody, scope: &LowerScope) -> Provenance {
    let range = body
        .syntax()
        .children()
        .filter(|n| n.kind() != SyntaxKind::ELSE_BRANCH)
        .map(|n| n.text_range())
        .fold(None::<rowan::TextRange>, |acc, r| {
            Some(acc.map_or(r, |a| a.cover(r)))
        });
    Provenance::new(
        scope.file_id,
        range.unwrap_or_else(|| body.syntax().text_range()),
        KindToken::synthetic(NodeClass::ConditionalBranch),
    )
}
