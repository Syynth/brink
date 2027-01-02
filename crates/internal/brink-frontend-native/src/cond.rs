//! The annotated-brace family's conditional/alternation half → `Conditional`
//! / `Sequence` (`docs/b0-sequencing.md` §B0.7, charter §6).
//!
//! Native disambiguates block-level vs. inline placement **positionally**,
//! not heuristically: a `CONDITIONAL_BLOCK`/`ALTERNATION_BLOCK` reached as a
//! direct `Block`/`ChoiceBody`/arm item (never wrapped in a `CONTENT_LINE`)
//! occupied its own line and lowers to a block-level `Stmt`; the same node
//! kind reached while walking a `CONTENT_LINE`'s children (this module's
//! caller, `body::lower_content_run`) shared a line with other content and
//! lowers to a `ContentPart::InlineConditional`/`InlineSequence` instead.
//! Old ink's dual inline/promoted lowering paths (`lower/conditional/`,
//! `lower/block/promotion.rs`) exist only because ink's CST doesn't make
//! this distinction structurally — native's does, so this module has one
//! lowering function per construct, not two.

use brink_syntax_native::SyntaxKind as N;
use brink_syntax_native::ast::{self, AstNode as _};
use brink_syntax_native::{SyntaxNode, SyntaxToken};

use brink_ir::hir::FileId;
use brink_ir::hir::spacing::{is_spacing, spring};
use brink_ir::provenance::{KindToken, NodeClass, Provenance};
use brink_ir::{
    Block, CondBranch, CondKind, Conditional, Content, ContentPart, Diagnostic, DiagnosticCode,
    Sequence, SequenceBranch, SequenceType, Stmt,
};

use super::body::{lower_block, lower_items, push_literal};
use super::element::Elements;
use super::expr::lower_expr;
use super::provenance::native_provenance;

fn diag(file: FileId, range: rowan::TextRange, code: DiagnosticCode) -> Diagnostic {
    Diagnostic {
        file,
        range,
        message: code.title().to_string(),
        code,
    }
}

/// `{if cond {…} else {…}}` / `{if cond: … else: …}` / `{match subj {…}}`.
///
/// **`CondKind` judgment call** (flagged for the coordinator — a likely
/// D4-style tripwire): a single `if`/`else` here has exactly one condition
/// and an optional else arm. **Correction (issue #1951, 2026-08-01
/// triage):** this comment used to claim "the grammar has no `else if`
/// chain" — false since #1258/#1261 (2026-07-22) added a flat `else if
/// <cond> { … }`/`else if <cond>: …` chain to `family.rs`'s
/// `conditional_block`/`else_branch` (and `control_flow.rs`'s statement-form
/// twin); it parses and executes correctly today. What that ruling did
/// *not* change is this function's shape: a flat native chain still lowers
/// through *nesting*, not a flat multi-branch list — the chain's `else`
/// arm opens a brace-less `CONDITIONAL_BLOCK` of its own (`family.rs::
/// else_branch`'s doc), which recurses back into this same function one
/// level down, producing an `InitialCondition` whose `else` branch's body
/// contains another, nested `Conditional`. Cross-frontend differential
/// testing (`crates/internal/brink-ir/tests/integration/b07_native_body.rs`) found that
/// ink's *own* natural spelling of the simple 2-branch shape
/// (`{cond: body - else: body2}`, `ConditionalWithExpr` plus a branchless
/// first body) lowers the same way, to `CondKind::InitialCondition`, never
/// `IfElse` — `IfElse` only appears for ink's independently-chained
/// multi-condition form (three or more `- cond:` branches, no shared
/// subject), a *flat* multi-branch shape native's own lowering never
/// constructs (it always nests instead, per the paragraph above). So
/// `InitialCondition` — not `IfElse` — is the faithful choice here: it is
/// what the equivalent ink source actually compiles to, and `lir::CondKind`
/// preserves the distinction all the way to codegen (`lir/lower/mod.rs`), so
/// this is a real semantic choice, not cosmetic. (`match` still uses
/// `Switch`, unaffected by this finding.) The practical fallout lands on
/// `brink_frontend_native::emit_native` (the respell emitter), not here: it has no `emit_*`
/// path that re-shapes an ink-sourced `CondKind::IfElse` into this nesting
/// — see that module's doc for the corrected framing.
///
/// `inline`: in a line of text, where a one-line arm doesn't end the line.
pub(super) fn lower_conditional(
    file_id: FileId,
    cb: &ast::ConditionalBlock,
    elements: &mut Elements,
    diags: &mut Vec<Diagnostic>,
    inline: bool,
) -> Conditional {
    let ptr = native_provenance(file_id, NodeClass::Conditional, cb.syntax());

    if cb.is_if() {
        let Some(cond_node) = cb.condition() else {
            diags.push(diag(
                file_id,
                cb.syntax().text_range(),
                DiagnosticCode::E020,
            ));
            return Conditional {
                ptr,
                kind: CondKind::InitialCondition,
                branches: Vec::new(),
            };
        };
        let condition = lower_expr(file_id, &cond_node, diags);
        // B1b (issue #1475): the template condition position of the `as`
        // binding — the same construct the statement form takes, so it
        // reuses the statement form's own lowering (and its E145
        // whole-condition check) verbatim rather than restating the rule.
        let binding = super::control_flow::lower_as_binding(
            file_id,
            cb.as_binding().as_ref(),
            &condition,
            diags,
        );
        let mut branches = Vec::new();
        let if_arm = cb.if_arm();
        // No dedicated arm node when the parser recovered from a missing
        // `if_arm` — fall back to the whole conditional's own span.
        let if_ptr = if_arm.as_ref().map_or(ptr, |arm| {
            native_provenance(file_id, NodeClass::ConditionalBranch, arm.syntax())
        });
        let if_body = if_arm.map_or_else(Block::default, |arm| {
            lower_arm_items(file_id, arm.syntax(), elements, diags, inline)
        });
        branches.push(CondBranch {
            ptr: if_ptr,
            condition: Some(condition),
            binding,
            body: if_body,
            container_id: None,
        });
        if let Some(eb) = cb.else_arm() {
            let else_ptr = native_provenance(file_id, NodeClass::ConditionalBranch, eb.syntax());
            let else_body = lower_arm_items(file_id, eb.syntax(), elements, diags, inline);
            branches.push(CondBranch {
                ptr: else_ptr,
                // Scoped strictly to the success arm — the `else` never
                // sees the binding.
                condition: None,
                binding: None,
                body: else_body,
                container_id: None,
            });
        }
        return Conditional {
            ptr,
            kind: CondKind::InitialCondition,
            branches,
        };
    }

    if cb.is_match() {
        let subject = if let Some(n) = cb.condition() {
            lower_expr(file_id, &n, diags)
        } else {
            diags.push(diag(
                file_id,
                cb.syntax().text_range(),
                DiagnosticCode::E020,
            ));
            brink_ir::Expr::Null
        };
        let branches: Vec<CondBranch> = cb
            .match_arms()
            .map(|arm| lower_match_arm(file_id, &arm, elements, diags))
            .collect();
        return Conditional {
            ptr,
            kind: CondKind::Switch(subject),
            branches,
        };
    }

    // Neither `if` nor `match` — the parser already recorded an error
    // (`family.rs::conditional_block`'s own `p.error`); don't re-diagnose,
    // just hand back an empty, well-formed shape.
    Conditional {
        ptr,
        kind: CondKind::IfElse,
        branches: Vec::new(),
    }
}

fn lower_match_arm(
    file_id: FileId,
    arm: &ast::MatchArm,
    elements: &mut Elements,
    diags: &mut Vec<Diagnostic>,
) -> CondBranch {
    let condition = arm.pattern_expr().map(|n| lower_expr(file_id, &n, diags));
    let body = if let Some(block) = arm.block() {
        lower_block(file_id, &block, elements, diags)
    } else if let Some(expr_node) = arm.bare_expr() {
        // `pattern => expr` with no braces: the arm's "body" is a single
        // expression, not prose. `Stmt::ExprStmt` is the closest existing
        // HIR shape ("expression evaluated for side effects") — a judgment
        // call, since the native grammar doc itself flags this shape as
        // under-specified (`syntax_kind.rs`'s `MATCH_PATTERN` doc: "a bare
        // expression grammar reused, not a real pattern language"). No
        // block-level construct exists for "the value of one expression"
        // in the prose dialect, so this is the least-invented fit.
        let stmts = vec![Stmt::ExprStmt(lower_expr(file_id, &expr_node, diags))];
        let tail = brink_ir::tail_from_stmts(&stmts);
        Block {
            label: None,
            stmts,
            container_id: None,
            tail,
        }
    } else {
        diags.push(diag(
            file_id,
            arm.syntax().text_range(),
            DiagnosticCode::E020,
        ));
        Block::default()
    };
    CondBranch {
        ptr: native_provenance(file_id, NodeClass::ConditionalBranch, arm.syntax()),
        condition,
        // `match` arms are patterns, not conditions — no binding position.
        binding: None,
        body,
        container_id: None,
    }
}

/// Lower an `IF_ARM`/`ELSE_BRANCH` (conditional-family flavor)'s body: a
/// nested `BLOCK` (braced-arm form) or the node's own direct children
/// (colon form — `family.rs::colon_body` opens no wrapper node).
fn lower_arm_items(
    file_id: FileId,
    arm_syntax: &SyntaxNode,
    elements: &mut Elements,
    diags: &mut Vec<Diagnostic>,
    inline: bool,
) -> Block {
    let braced = arm_syntax.children().find(|n| n.kind() == N::BLOCK);
    let items: Vec<SyntaxNode> = braced.as_ref().unwrap_or(arm_syntax).children().collect();
    let mut stmts = match else_if(arm_syntax) {
        Some(chained) if inline => {
            let chained = lower_conditional(file_id, &chained, elements, diags, true);
            vec![Stmt::Content(Content {
                ptr: None,
                parts: vec![ContentPart::InlineConditional(chained)],
                tags: Vec::new(),
            })]
        }
        _ => lower_items(file_id, &items, 0, elements, diags),
    };
    let one_line = !arm_syntax.text().contains_char('\n');
    if inline && one_line && matches!(stmts.last(), Some(Stmt::EndOfLine)) {
        stmts.pop();
    }
    if braced.is_none() && one_line && (inline || items.is_empty()) {
        let colon = || {
            arm_syntax
                .children_with_tokens()
                .filter_map(rowan::NodeOrToken::into_token)
                .find(|token| token.kind() == N::COLON)
        };
        let end = items.last().map_or_else(colon, SyntaxNode::last_token);
        keep_trailing_space(&mut stmts, end);
        // On a line of its own, a branch with only a space is a blank line, as
        // in ink (#3768).
        if !inline && !stmts.is_empty() {
            stmts.push(Stmt::EndOfLine);
        }
    }
    if braced.is_none() {
        keep_leading_space(&mut stmts, items.first());
    }
    let tail = brink_ir::tail_from_stmts(&stmts);
    Block {
        label: None,
        stmts,
        container_id: None,
        tail,
    }
}

/// The `if` of an `else if`, which is the whole branch. It has no braces of its
/// own, so it's on the same line as what comes after the outer `}`.
fn else_if(arm_syntax: &SyntaxNode) -> Option<ast::ConditionalBlock> {
    let is_bare = |it: &ast::ConditionalBlock| {
        it.syntax()
            .first_token()
            .is_some_and(|token| token.kind() != N::L_BRACE)
    };
    arm_syntax
        .children()
        .find_map(ast::ConditionalBlock::cast)
        .filter(is_bare)
}

/// The space before a branch's first item shows after other text, as in ink:
/// `p{if x: a}` is `p a` (#3811). On a line of its own, an item's indentation
/// isn't such a space.
fn keep_leading_space(stmts: &mut Vec<Stmt>, first: Option<&SyntaxNode>) {
    let spaced = first
        .and_then(SyntaxNode::prev_sibling_or_token)
        .filter(|space| space.kind() == N::WHITESPACE)
        .is_some_and(|space| {
            space
                .prev_sibling_or_token()
                .is_some_and(|before| before.kind() != N::NEWLINE)
        });
    match stmts.first_mut() {
        Some(Stmt::Content(content)) if spaced => {
            content.parts.insert(0, ContentPart::Spring);
        }
        Some(Stmt::Divert(_) | Stmt::TunnelCall(_)) if spaced => {
            stmts.insert(0, spring());
        }
        _ => {}
    }
}

/// The space at the end of a branch shows before other text, as in ink:
/// `{if x:{n} }y` is `1 y` (#3930). Like there, it's part of the text. The one
/// before `else` only separates the word.
///
/// `end` is the last token of the branch's last item, or what an empty branch
/// comes after.
fn keep_trailing_space(stmts: &mut Vec<Stmt>, end: Option<SyntaxToken>) {
    let Some(end) = end else { return };
    let is_space = |token: &SyntaxToken| token.kind() == N::WHITESPACE;
    let next = end.next_token();
    let spaced = end.text().ends_with(is_spacing) || next.as_ref().is_some_and(is_space);
    let before_else = std::iter::successors(next, SyntaxToken::next_token)
        .find(|token| !is_space(token))
        .is_some_and(|token| token.kind() == N::KW_ELSE);
    if !spaced || before_else {
        return;
    }
    match stmts.last_mut() {
        Some(Stmt::Content(content)) if content.tags.is_empty() => {
            let has_space = matches!(
                content.parts.last(),
                Some(ContentPart::Text(text)) if text.ends_with(is_spacing)
            );
            if !has_space {
                push_literal(&mut content.parts, " ");
            }
        }
        None => stmts.push(spring()),
        _ => {}
    }
}

/// `{~ …}` shuffle / `{& …}` cycle / `{! …}` once / `{| …}` stopping.
/// `is_block_level`: whether this alternation occupies its own line (a
/// direct block/arm/choice-body item). Only then does each branch start with
/// an `EndOfLine`, as the branches of a multi-line sequence do in ink.
pub(super) fn lower_alternation(
    file_id: FileId,
    ab: &ast::AlternationBlock,
    elements: &mut Elements,
    diags: &mut Vec<Diagnostic>,
    is_block_level: bool,
) -> Sequence {
    let ptr = native_provenance(file_id, NodeClass::Sequence, ab.syntax());
    let kind = sequence_type(ab);
    let entries: Vec<ast::Entry> = ab.entries().collect();

    let branches: Vec<SequenceBranch> = if entries.is_empty() {
        lower_inline_alternation_branches(file_id, ab.syntax(), elements, diags, is_block_level)
    } else {
        entries
            .iter()
            .map(|e| {
                let branch_ptr = native_provenance(file_id, NodeClass::SequenceBranch, e.syntax());
                let items: Vec<SyntaxNode> = e.items().collect();
                let mut stmts = lower_items(file_id, &items, 0, elements, diags);
                if is_block_level {
                    stmts.insert(0, Stmt::EndOfLine);
                }
                let tail = brink_ir::tail_from_stmts(&stmts);
                SequenceBranch {
                    ptr: branch_ptr,
                    body: Block {
                        label: None,
                        stmts,
                        container_id: None,
                        tail,
                    },
                }
            })
            .collect()
    };

    Sequence {
        ptr,
        kind,
        branches,
        container_id: None,
        counter_id: None,
    }
}

fn sequence_type(ab: &ast::AlternationBlock) -> SequenceType {
    let marker: Option<SyntaxToken> = ab.marker_token();
    match marker.map(|t| t.kind()) {
        Some(N::TILDE) => SequenceType::SHUFFLE,
        Some(N::AMP) => SequenceType::CYCLE,
        Some(N::BANG) => SequenceType::ONCE,
        // `|` (stopping) and the "no marker recognized" fallback share the
        // same default — native has no combinator syntax (each block picks
        // exactly one marker char, unlike ink's `shuffle stopping` word
        // annotations), so there is no "empty mask" case to special-case.
        _ => SequenceType::STOPPING,
    }
}

/// Single-line, pipe-separated alternatives (`{~ red|blue|green}`). No
/// per-alternative wrapper node exists in the CST
/// (`family.rs::inline_alternatives`) — split `ALTERNATION_BLOCK`'s raw
/// children on top-level `PIPE` tokens ourselves.
fn lower_inline_alternation_branches(
    file_id: FileId,
    ab_syntax: &SyntaxNode,
    elements: &mut Elements,
    diags: &mut Vec<Diagnostic>,
    is_block_level: bool,
) -> Vec<SequenceBranch> {
    let mut branches = Vec::new();
    let mut current: Vec<SyntaxNode> = Vec::new();
    let mut past_marker = false;
    // The last token of what the current branch has, or of what it comes after.
    let mut end = None;

    for el in ab_syntax.children_with_tokens() {
        match el {
            rowan::NodeOrToken::Node(n) if n.kind() == N::ALTERNATION_MARKER => {
                past_marker = true;
                end = n.last_token();
            }
            rowan::NodeOrToken::Node(n) if past_marker => {
                end = n.last_token();
                current.push(n);
            }
            rowan::NodeOrToken::Token(t) if past_marker && t.kind() == N::PIPE => {
                branches.push(finish_inline_branch(
                    file_id,
                    ab_syntax,
                    &current,
                    end.replace(t),
                    elements,
                    diags,
                    is_block_level,
                ));
                current.clear();
            }
            _ => {}
        }
    }
    branches.push(finish_inline_branch(
        file_id,
        ab_syntax,
        &current,
        end,
        elements,
        diags,
        is_block_level,
    ));
    branches
}

/// This alternative's own span (issue #404): the union of its child nodes.
/// No dedicated per-alternative wrapper node exists in the CST (this
/// module's doc), so the union range does not correspond to any single
/// live syntax node — the [`KindToken::SYNTHETIC_RAW`] marker keeps this
/// honest (never resolves back to a node) while still carrying a real byte
/// range for span-consuming tools (diagnostics, editor folding). An empty
/// alternative (e.g. a bare trailing `|`) falls back to the whole
/// alternation block's span.
fn branch_span(file_id: FileId, items: &[SyntaxNode], ab_syntax: &SyntaxNode) -> Provenance {
    let range = items
        .iter()
        .map(SyntaxNode::text_range)
        .fold(None::<rowan::TextRange>, |acc, r| {
            Some(acc.map_or(r, |a| a.cover(r)))
        });
    Provenance::new(
        file_id,
        range.unwrap_or_else(|| ab_syntax.text_range()),
        KindToken::synthetic(NodeClass::SequenceBranch),
    )
}

fn finish_inline_branch(
    file_id: FileId,
    ab_syntax: &SyntaxNode,
    items: &[SyntaxNode],
    end: Option<SyntaxToken>,
    elements: &mut Elements,
    diags: &mut Vec<Diagnostic>,
    is_block_level: bool,
) -> SequenceBranch {
    let ptr = branch_span(file_id, items, ab_syntax);
    // Never trailing-EOL: a pipe-separated alternative is a fragment, not a
    // whole line (see `body::lower_content_run`'s doc). Only the leading
    // `EndOfLine` (added below, for the block-level case) marks a line
    // boundary here.
    let mut stmts = super::body::lower_content_run(file_id, items, None, elements, diags, false);
    keep_leading_space(&mut stmts, items.first());
    keep_trailing_space(&mut stmts, end);
    if is_block_level {
        stmts.insert(0, Stmt::EndOfLine);
    }
    let tail = brink_ir::tail_from_stmts(&stmts);
    SequenceBranch {
        ptr,
        body: Block {
            label: None,
            stmts,
            container_id: None,
            tail,
        },
    }
}
