//! Weave body lowering — `WeaveBackend`, `lower_weave_body`, and
//! `LowerBlock` impls for `KnotBody` / `StitchBody`.

use brink_syntax::ast::{self, AstNode};

use brink_ir::layout::NESTED_WEAVE;
use brink_ir::{
    Block, Choice, ChoiceSet, ChoiceSetContext, IncludeMark, Layout, Name, OpenChoices, Stmt,
};

use super::super::backbone::{BodyChild, classify_body_child};
use super::super::choice::{LowerChoice, lower_gather_to_block};
use super::super::content::{BodyBackend, ContentAccumulator};
use super::super::context::{LowerScope, LowerSink, Lowered};
use super::super::structure::include_site;
use super::LowerBlock;

// ─── WeaveBackend ───────────────────────────────────────────────────

/// Weave backend that collects `WeaveItem`s and calls `fold_weave` on finish.
pub(super) struct WeaveBackend {
    items: Vec<WeaveItem>,
    /// The depth the weave starts at. In a `{…}` block (`None`), that of its
    /// first choice or gather.
    base_depth: Option<usize>,
    layout: Layout,
}

impl WeaveBackend {
    /// For a `{…}` block.
    pub(super) fn new(layout: Layout) -> Self {
        Self {
            items: Vec::new(),
            base_depth: None,
            layout,
        }
    }

    /// For the content of a file, knot or stitch, which starts at depth 1
    /// even when a deeper choice comes first.
    fn for_flow(layout: Layout) -> Self {
        Self {
            items: Vec::new(),
            base_depth: Some(1),
            layout,
        }
    }

    pub(super) fn push_choice(&mut self, choice: brink_ir::Choice, depth: usize) {
        self.items.push(WeaveItem::Choice {
            choice: Box::new(choice),
            depth,
        });
    }

    pub(super) fn push_gather(&mut self, block: Block, depth: usize) {
        self.items.push(WeaveItem::Continuation { block, depth });
    }
}

impl BodyBackend for WeaveBackend {
    fn push_stmt(&mut self, stmt: Stmt) {
        self.items.push(WeaveItem::Stmt(stmt));
    }

    fn last_stmt_mut(&mut self) -> Option<&mut Stmt> {
        match self.items.last_mut() {
            Some(WeaveItem::Stmt(stmt)) => Some(stmt),
            _ => None,
        }
    }

    fn finish(self) -> Block {
        let mut items = self.items;
        mark_includes_under_choices(&mut items);
        match self.base_depth {
            Some(depth) => fold_weave_at_depth(items, depth, Before::Text, self.layout),
            None => fold_weave(items, self.layout),
        }
    }
}

// ─── KnotBody ───────────────────────────────────────────────────────

impl LowerBlock for ast::KnotBody {
    fn lower_block(&self, scope: &LowerScope, sink: &mut impl LowerSink) -> Lowered<Block> {
        Ok(lower_weave_body(self.syntax(), scope, sink))
    }
}

// ─── StitchBody ─────────────────────────────────────────────────────

impl LowerBlock for ast::StitchBody {
    fn lower_block(&self, scope: &LowerScope, sink: &mut impl LowerSink) -> Lowered<Block> {
        Ok(lower_weave_body(self.syntax(), scope, sink))
    }
}

// ─── Weave body (shared by KnotBody, StitchBody, SourceFile root) ──

/// Lower body children with full weave folding.
///
/// Used by `KnotBody`, `StitchBody`, and the source file root content.
pub fn lower_weave_body(
    parent: &brink_syntax::SyntaxNode,
    scope: &LowerScope,
    sink: &mut impl LowerSink,
) -> Block {
    let mut acc = ContentAccumulator::new(WeaveBackend::for_flow(scope.layout), scope);

    for child in parent.children() {
        match classify_body_child(&child) {
            BodyChild::ContentLine(cl) => {
                acc.handle(&cl, scope, sink);
            }
            BodyChild::LogicLine(ll) => {
                acc.handle(&ll, scope, sink);
            }
            BodyChild::TagLine(tl) => {
                acc.handle(&tl, scope, sink);
            }
            BodyChild::AnnotationLine(al) => {
                // NS-A2: consumed by the knot/stitch leading-run owner;
                // misplaced lines diagnose E112 at the chokepoint.
                super::super::directive::handle_annotation_line(&al, sink);
            }
            BodyChild::DivertNode(dn) => {
                acc.handle(&dn, scope, sink);
            }
            BodyChild::InlineLogic(il) => {
                acc.handle(&il, scope, sink);
            }
            BodyChild::MultilineBlock(mb) => {
                acc.handle(&mb, scope, sink);
            }

            BodyChild::Choice(c) => {
                acc.flush();
                let depth = c.bullets().map_or(1, |b| b.depth());
                if let Ok(choice) = c.lower_choice(scope, sink) {
                    acc.backend_mut().push_choice(choice, depth);
                }
            }
            BodyChild::Gather(g) => {
                acc.flush();
                let depth = g.dashes().map_or(1, |d| d.depth());
                acc.backend_mut()
                    .push_gather(lower_gather_to_block(&g, scope, sink), depth);
                if let Some(c) = g.choice() {
                    let choice_depth = c.bullets().map_or(1, |b| b.depth());
                    if let Ok(choice) = c.lower_choice(scope, sink) {
                        acc.backend_mut().push_choice(choice, choice_depth);
                    }
                }
            }

            // The file's text plays here (#1564), but only in the root
            // content. In a knot, ink plays none of it.
            BodyChild::Include(include) => {
                let site = include_site(scope, &include);
                if site.plays_text {
                    acc.flush();
                    acc.backend_mut()
                        .push_stmt(Stmt::Include(IncludeMark::Site {
                            site,
                            under_choice: false,
                        }));
                }
            }

            BodyChild::Structural | BodyChild::Trivia => {}
        }
    }

    acc.finish()
}

// ─── WeaveItem + Weave folding ─────────────────────────────────────

pub enum WeaveItem {
    Choice { choice: Box<Choice>, depth: usize },
    Continuation { block: Block, depth: usize },
    Stmt(Stmt),
}

/// Which `INCLUDE`s come after a choice, with no gather in between. In the
/// folded weave, that's no longer clear.
fn mark_includes_under_choices(items: &mut [WeaveItem]) {
    let mut in_choice = false;
    for item in items {
        match item {
            WeaveItem::Choice { .. } => in_choice = true,
            WeaveItem::Continuation { .. } => in_choice = false,
            WeaveItem::Stmt(Stmt::Include(IncludeMark::Site { under_choice, .. })) => {
                *under_choice = in_choice;
            }
            WeaveItem::Stmt(_) => {}
        }
    }
}

/// Fold a flat stream of `WeaveItem`s into a recursively nested `Block`.
///
/// Matches the reference ink compiler's `ConstructWeaveHierarchyFromIndentation`:
/// items at deeper depths are recursively folded and inserted into the preceding
/// weave point's body. The base depth is that of the first weave point.
pub fn fold_weave(items: Vec<WeaveItem>, layout: Layout) -> Block {
    let base_depth = determine_base_depth(&items);
    fold_weave_at_depth(items, base_depth, Before::Text, layout)
}

/// Determine the base depth from the first choice or gather in the list.
fn determine_base_depth(items: &[WeaveItem]) -> usize {
    for item in items {
        match item {
            WeaveItem::Choice { depth, .. } | WeaveItem::Continuation { depth, .. } => {
                return *depth;
            }
            WeaveItem::Stmt(_) => {}
        }
    }
    1
}

/// Fold items at a given base depth. Items at deeper depths are collected
/// and recursively folded into the preceding weave point's body.
///
/// `before` says what stands before these items, with no gather in between.
#[expect(
    clippy::too_many_lines,
    reason = "grew past 100 lines with S1's per-return-point `tail` derivation \
              (docs/block-effect-model.md §10 row j); the control flow itself \
              is unchanged from before that slice"
)]
fn fold_weave_at_depth(
    items: Vec<WeaveItem>,
    base_depth: usize,
    before: Before,
    layout: Layout,
) -> Block {
    // Phase 1: Group nested items into sub-weaves (matching ConstructWeaveHierarchyFromIndentation)
    let items = nest_deeper_items(items, base_depth, layout);

    // Phase 2: Build choice sets from the now-single-depth stream.
    //
    // Key invariant: everything after a gather nests *inside* the gather's
    // continuation block. When we encounter a Continuation after accumulated
    // choices, we recursively fold all remaining items into the continuation
    // and stop — producing a nested tree, not flat siblings.
    let mut stmts = Vec::new();
    let mut choice_acc: Vec<Choice> = Vec::new();
    let mut last_standalone_label: Option<Name> = None;
    // Tracks where in `stmts` a standalone labeled gather's content begins,
    // so we can retroactively wrap it in a LabeledBlock if no choices follow.
    let mut gather_stmts_start: Option<usize> = None;

    let mut iter = items.into_iter();
    while let Some(item) = iter.next() {
        match item {
            WeaveItem::Stmt(stmt) => {
                if choice_acc.is_empty() {
                    stmts.push(stmt);
                } else {
                    // Content between choices belongs to the previous choice's body
                    // (matches reference ink's addContentToPreviousWeavePoint)
                    if let Some(c) = choice_acc.last_mut() {
                        c.body.stmts.push(stmt);
                    }
                }
            }
            WeaveItem::Choice { choice, .. } => {
                choice_acc.push(*choice);
            }
            WeaveItem::Continuation { block, depth } => {
                if choice_acc.is_empty() {
                    // When a gather arrives while a previous labeled gather
                    // is pending, nest it (and everything after it) inside
                    // the previous one.  This mirrors inklecate's
                    // tail-nesting: `-> opts` loops back to opts, and because
                    // test is nested inside opts, test is naturally
                    // re-entered.
                    if let Some(start) = gather_stmts_start.take()
                        && let Some(prev_label) = last_standalone_label.take()
                    {
                        let mut gather_stmts = stmts.split_off(start);
                        // Recurse: fold the new gather + remaining items.
                        let mut remaining = vec![WeaveItem::Continuation { block, depth }];
                        remaining.extend(iter);
                        let nested = fold_weave_at_depth(
                            remaining,
                            base_depth,
                            Before::stmts(&gather_stmts),
                            layout,
                        );
                        gather_stmts.extend(nested.stmts);

                        let prev_tail = brink_ir::tail_from_stmts(&gather_stmts);
                        stmts.push(Stmt::LabeledBlock(Box::new(Block {
                            label: Some(prev_label),
                            stmts: gather_stmts,
                            container_id: None,
                            tail: prev_tail,
                        })));
                        let tail = brink_ir::tail_from_stmts(&stmts);
                        return Block {
                            label: None,
                            stmts,
                            container_id: None,
                            tail,
                        };
                    }
                    if block.label.is_none()
                        && (layout.is_ink()
                            || before == Before::NestedWeave
                            || Before::stmts(&stmts) == Before::NestedWeave)
                    {
                        let mut gather = block;
                        let nested =
                            fold_weave_at_depth(iter.collect(), base_depth, Before::Text, layout);
                        gather.stmts.extend(nested.stmts);
                        gather.recompute_tail();
                        stmts.push(Stmt::LabeledBlock(Box::new(gather)));
                        let tail = brink_ir::tail_from_stmts(&stmts);
                        return Block {
                            label: None,
                            stmts,
                            container_id: None,
                            tail,
                        };
                    }
                    // Standalone gather — emit content as stmts, save label
                    gather_stmts_start = block.label.as_ref().map(|_| stmts.len());
                    emit_standalone_gather(&mut stmts, &block);
                    last_standalone_label = block.label;
                } else {
                    // Gather after choices — label was consumed as opening label.
                    // Collect remaining items, fold them recursively, and nest
                    // everything into the continuation.
                    let mut continuation = block;
                    let remaining: Vec<WeaveItem> = iter.collect();
                    if !remaining.is_empty() {
                        let nested =
                            fold_weave_at_depth(remaining, base_depth, Before::Text, layout);
                        continuation.stmts.extend(nested.stmts);
                    }
                    flush_choices(
                        &mut stmts,
                        &mut choice_acc,
                        continuation,
                        last_standalone_label.take(),
                        gather_stmts_start.take(),
                        base_depth,
                    );
                    // All remaining items consumed — we're done
                    let tail = brink_ir::tail_from_stmts(&stmts);
                    return Block {
                        label: None,
                        stmts,
                        container_id: None,
                        tail,
                    };
                }
            }
        }
    }

    // If a standalone labeled gather was never consumed by a choice set,
    // retroactively wrap its content in a LabeledBlock so the planning phase
    // allocates a container for it (making it a valid divert target).
    if choice_acc.is_empty()
        && let Some(start) = gather_stmts_start
        && let Some(label) = last_standalone_label.take()
    {
        let gather_stmts = stmts.split_off(start);
        let gather_tail = brink_ir::tail_from_stmts(&gather_stmts);
        stmts.push(Stmt::LabeledBlock(Box::new(Block {
            label: Some(label),
            stmts: gather_stmts,
            container_id: None,
            tail: gather_tail,
        })));
    }

    flush_choices(
        &mut stmts,
        &mut choice_acc,
        Block::default(),
        last_standalone_label.take(),
        gather_stmts_start,
        base_depth,
    );
    let tail = brink_ir::tail_from_stmts(&stmts);
    Block {
        label: None,
        stmts,
        container_id: None,
        tail,
    }
}

fn ends_in_choices(block: &Block) -> bool {
    match block.stmts.last() {
        Some(Stmt::LabeledBlock(inner)) => ends_in_choices(inner),
        Some(Stmt::ChoiceSet(_)) => true,
        _ => false,
    }
}

/// What a weave section comes after, when it's folded on its own.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Before {
    Text,
    /// An `INCLUDE` or open choices ([`OpenChoices`]). A gather needs a
    /// container of its own, for loose ends to go to.
    NestedWeave,
}

impl Before {
    fn stmts(stmts: &[Stmt]) -> Self {
        if stmts.iter().any(|s| matches!(s, Stmt::Include(_))) {
            Self::NestedWeave
        } else {
            Self::Text
        }
    }
}

/// Extract runs of deeper-depth items and recursively fold them into nested blocks,
/// inserting the result into the preceding weave point's body.
fn nest_deeper_items(items: Vec<WeaveItem>, base_depth: usize, layout: Layout) -> Vec<WeaveItem> {
    let mut result = Vec::new();
    let mut iter = items.into_iter().peekable();

    while let Some(item) = iter.next() {
        let depth = item_depth(&item);

        if let Some(d) = depth
            && d > base_depth
        {
            // Collect all consecutive items at this deeper depth or beyond
            let inner_depth = d;
            let mut nested_items = vec![item];
            while let Some(peeked) = iter.peek() {
                if let Some(d) = item_depth(peeked)
                    && d <= base_depth
                {
                    break;
                }
                if let Some(next) = iter.next() {
                    nested_items.push(next);
                }
            }
            let start = nested_items.iter().find_map(|item| match item {
                WeaveItem::Choice { choice, .. } => Some(choice.ptr.text_range()),
                _ => None,
            });
            let mut nested_block =
                fold_weave_at_depth(nested_items, inner_depth, Before::Text, layout);

            // Attach the nested block to the previous weave point's body
            if let Some(WeaveItem::Choice { choice, .. }) = result.last_mut() {
                choice.body.stmts.extend(nested_block.stmts);
            } else {
                // What follows at this depth goes on from the nested weave,
                // and doesn't wait for its choices, when it's in no choice.
                let in_choice = result
                    .iter()
                    .rfind(|item| item_depth(item).is_some())
                    .is_some_and(|item| matches!(item, WeaveItem::Choice { .. }));
                if !in_choice && iter.peek().is_some() {
                    let before = if ends_in_choices(&nested_block) {
                        Before::NestedWeave
                    } else {
                        Before::Text
                    };
                    let rest =
                        fold_weave_at_depth(iter.by_ref().collect(), base_depth, before, layout);
                    nested_block.continue_with(rest.stmts, |_| OpenChoices::NESTED);
                }
                // ink gives the nested weave a container.
                else if layout.is_ink()
                    && let Some(range) = start
                {
                    nested_block.label = Some(Name {
                        text: format!("{NESTED_WEAVE}{:?}", range.start()),
                        range,
                    });
                    nested_block.recompute_tail();
                    result.push(WeaveItem::Stmt(Stmt::LabeledBlock(Box::new(nested_block))));
                    continue;
                }
                for stmt in nested_block.stmts {
                    result.push(WeaveItem::Stmt(stmt));
                }
            }
        } else {
            result.push(item);
        }
    }

    result
}

fn item_depth(item: &WeaveItem) -> Option<usize> {
    match item {
        WeaveItem::Choice { depth, .. } | WeaveItem::Continuation { depth, .. } => Some(*depth),
        WeaveItem::Stmt(_) => None,
    }
}

#[expect(clippy::cast_possible_truncation)]
fn flush_choices(
    stmts: &mut Vec<Stmt>,
    choice_acc: &mut Vec<Choice>,
    continuation: Block,
    opening_label: Option<Name>,
    gather_stmts_start: Option<usize>,
    base_depth: usize,
) {
    if choice_acc.is_empty() {
        return;
    }
    let mut choices = std::mem::take(choice_acc);
    // Weave folding may have appended trailing content directly into a
    // choice's body (`WeaveItem::Stmt` between choices) or into the
    // continuation (nested-depth folding) after each was first built —
    // `tail` only reflects the state at construction time, so re-derive it
    // here from the final `stmts` before these blocks are sealed into the
    // `ChoiceSet` (docs/block-effect-model.md §10 row j).
    for choice in &mut choices {
        choice.body.recompute_tail();
    }
    let mut continuation = continuation;
    continuation.recompute_tail();
    let cs = Stmt::ChoiceSet(Box::new(ChoiceSet {
        choices,
        continuation,
        context: ChoiceSetContext::Weave,
        depth: base_depth as u32,
        gather_id: None,
        open: None,
    }));
    if let Some(label) = opening_label {
        // Move statements emitted after the standalone gather into the
        // labeled block so they live inside the gather container.  This
        // ensures thread calls and other code between the gather label
        // and the first choice are re-executed when looping back.
        let mut labeled_stmts = gather_stmts_start.map_or_default(|start| stmts.split_off(start));
        labeled_stmts.push(cs);
        let tail = brink_ir::tail_from_stmts(&labeled_stmts);
        stmts.push(Stmt::LabeledBlock(Box::new(Block {
            label: Some(label),
            stmts: labeled_stmts,
            container_id: None,
            tail,
        })));
    } else {
        stmts.push(cs);
    }
}

/// Emit a standalone gather's content as statements.
///
/// The label is preserved by the caller for potential use as an opening label
/// on a subsequent choice set.
fn emit_standalone_gather(stmts: &mut Vec<Stmt>, block: &Block) {
    for stmt in &block.stmts {
        stmts.push(stmt.clone());
    }
}
