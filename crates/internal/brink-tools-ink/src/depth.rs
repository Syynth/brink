//! Depth/indent computation: build a map from source line number to
//! indentation depth by walking the lowered HIR tree.
//!
//! This stage runs first in the [`crate::format`] pipeline — its output
//! (`depth_map`) is consumed by line classification, which folds the depth
//! into each [`crate::classify::ClassifiedLine`].

use std::collections::BTreeMap;

use brink_ir::hir::spacing::is_spacing;
use brink_syntax::SyntaxNode;
use brink_syntax::syntax_kind::SyntaxKind;
use rowan::{Direction, TextRange};

use crate::classify::{choice_depth, gather_depth, starts_line};

// ── Line starts helper ──────────────────────────────────────────────

pub(crate) fn build_line_starts(source: &str) -> Vec<usize> {
    std::iter::once(0)
        .chain(source.match_indices('\n').map(|(i, _)| i + 1))
        .collect()
}

/// Find the line number for a byte offset.
pub(crate) fn line_for_offset(line_starts: &[usize], offset: usize) -> usize {
    match line_starts.binary_search(&offset) {
        Ok(i) => i,
        Err(i) => i.saturating_sub(1),
    }
}

// ── HIR-based depth map ─────────────────────────────────────────────

/// The lines of the text before the first knot, or of one knot or stitch with
/// its header and without the stitches in it. Lines don't take their depth from
/// a line of another section.
struct Section {
    /// Its first line. It goes on until the next section starts.
    start: usize,
    /// The depth of its text.
    depth: u32,
}

/// Build a map from line number → indentation depth by walking the HIR tree.
pub(crate) fn build_depth_map(
    source: &str,
    line_starts: &[usize],
    root: &SyntaxNode,
    hir_file: &brink_ir::HirFile,
) -> Vec<u32> {
    let mut map = DepthMap::new(line_starts, root);
    let line_of = |range: TextRange| line_for_offset(line_starts, range.start().into());

    // Root content (before first knot) — depth 0.
    map.walk_block(&hir_file.root_content, 0);
    let mut sections = vec![Section { start: 0, depth: 0 }];
    let mut headers = Vec::new();

    for knot in &hir_file.knots {
        // Knot header is at depth 0.
        // Knot body content is at depth 1.
        let start = line_of(knot.ptr.text_range());
        sections.push(Section { start, depth: 1 });
        headers.push(start);
        map.walk_block(&knot.body, 1);

        for stitch in &knot.stitches {
            // Stitch header at depth 1 (inside knot).
            map.set(stitch.ptr.text_range(), 1);
            // Stitch body content is at depth 2.
            sections.push(Section {
                start: line_of(stitch.ptr.text_range()),
                depth: 2,
            });
            map.walk_block(&stitch.body, 2);
        }
    }
    let lines = map.finish(root);

    sections.sort_by_key(|section| section.start);
    let ends: Vec<usize> = sections.iter().skip(1).map(|next| next.start).collect();
    let mut depths = Vec::with_capacity(lines.len());
    for (section, end) in sections.iter().zip(ends.into_iter().chain([lines.len()])) {
        let is_declaration =
            |line: usize| starts_with_declaration(&source[line_starts[section.start + line]..]);
        let lines = &lines[section.start..end];
        depths.extend(fill_depths(lines, section.depth, is_declaration));
    }
    // Only now, since the text after a header is deeper than the header.
    for header in headers {
        depths[header] = 0;
    }
    depths
}

/// A line that a choice or a gather starts.
#[derive(Clone, Copy)]
struct Marker {
    depth: u32,
    /// The depth of the lines below that belong to it.
    body: u32,
}

/// What the HIR says about the depth of each line.
struct DepthMap<'a> {
    line_starts: &'a [usize],
    /// `None` is a line that the HIR says nothing about.
    lines: Vec<Option<u32>>,
    /// The choices and gathers that start a line, by that line.
    nodes: BTreeMap<usize, SyntaxNode>,
    markers: BTreeMap<usize, Marker>,
}

impl<'a> DepthMap<'a> {
    fn new(line_starts: &'a [usize], root: &SyntaxNode) -> Self {
        let nodes = root
            .descendants()
            .filter(|node| matches!(node.kind(), SyntaxKind::CHOICE | SyntaxKind::GATHER))
            .filter(starts_line)
            .map(|node| {
                let start = node.text_range().start().into();
                (line_for_offset(line_starts, start), node)
            })
            .collect();
        Self {
            line_starts,
            lines: vec![None; line_starts.len()],
            nodes,
            markers: BTreeMap::new(),
        }
    }

    fn line_of(&self, range: TextRange) -> usize {
        line_for_offset(self.line_starts, range.start().into())
    }

    fn set(&mut self, range: TextRange, depth: u32) {
        let line = self.line_of(range);
        if let Some(known) = self.lines.get_mut(line) {
            *known = (*known).max(Some(depth));
        }
    }

    /// The choice at `range` is at `depth`. In `- * a`, the line is the
    /// gather's, and what's below is the choice's.
    fn set_choice(&mut self, range: TextRange, depth: u32) {
        self.set(range, depth);
        let line = self.line_of(range);
        if self.nodes.contains_key(&line) {
            let body = depth + 1;
            self.markers
                .entry(line)
                .and_modify(|marker| marker.body = body)
                .or_insert(Marker { depth, body });
        }
    }

    /// The gather on `line` is at `depth`.
    fn set_gather(&mut self, line: usize, depth: u32) {
        if self.nodes.contains_key(&line) {
            let body = depth + 1;
            self.markers.insert(line, Marker { depth, body });
        }
    }

    /// The line of the gather that ends the choices of a weave, of which
    /// `last` is the last.
    fn gather_after(&self, last: &brink_ir::Choice) -> Option<usize> {
        let node = self.nodes.get(&self.line_of(last.ptr.text_range()))?;
        let choice = match node.kind() {
            SyntaxKind::GATHER => node.children().find(|n| n.kind() == SyntaxKind::CHOICE)?,
            _ => node.clone(),
        };
        let depth = choice_depth(&choice);
        let gather = node
            .siblings(Direction::Next)
            .skip(1)
            .find(|next| match next.kind() {
                SyntaxKind::GATHER => gather_depth(next) <= depth,
                SyntaxKind::CHOICE => choice_depth(next) <= depth,
                _ => false,
            })?;
        (gather.kind() == SyntaxKind::GATHER).then(|| self.line_of(gather.text_range()))
    }

    /// The depths, with those of gathers and `~` lines that the HIR has no
    /// position for. They go by what comes before them in the same body.
    fn finish(mut self, root: &SyntaxNode) -> Vec<Option<u32>> {
        for (&line, marker) in &self.markers {
            self.lines[line] = Some(marker.depth);
        }
        for parent in root.descendants() {
            // The depth for a gather and for a `~` line here. They differ only
            // right after another gather.
            let (mut gather, mut logic) = (None, None);
            for child in parent.children().filter(starts_line) {
                let line = self.line_of(child.text_range());
                let Some(depth) = self.lines.get_mut(line) else {
                    continue;
                };
                match child.kind() {
                    SyntaxKind::GATHER => *depth = depth.or(gather),
                    SyntaxKind::LOGIC_LINE => *depth = depth.or(logic),
                    _ => {}
                }
                let Some(depth) = *depth else { continue };
                logic = Some(self.markers.get(&line).map_or(depth, |marker| marker.body));
                gather = match child.kind() {
                    SyntaxKind::GATHER => Some(depth),
                    _ => logic,
                };
            }
        }
        self.lines
    }

    /// Walk a Block recursively, setting depth for lines that correspond to
    /// source spans in the HIR.
    fn walk_block(&mut self, block: &brink_ir::Block, depth: u32) {
        if let Some(label) = &block.label {
            self.set(label.range, depth);
        }
        for stmt in &block.stmts {
            self.walk_stmt(stmt, depth, depth);
        }
    }

    fn walk_choices(&mut self, cs: &brink_ir::ChoiceSet, depth: u32, gather_depth: u32) {
        for choice in &cs.choices {
            self.set_choice(choice.ptr.text_range(), depth);
            self.walk_block(&choice.body, depth + 1);
        }
        // The gather after the choices pops back to the depth that started
        // this weave. What's below it is indented deeper.
        let gather_line = match &cs.continuation.label {
            Some(label) => {
                self.set(label.range, gather_depth);
                Some(self.line_of(label.range))
            }
            None => cs.choices.last().and_then(|last| self.gather_after(last)),
        };
        if let Some(line) = gather_line {
            self.set_gather(line, gather_depth);
        }
        for stmt in &cs.continuation.stmts {
            // Stmts on the same line as the gather marker stay at
            // gather_depth (e.g. `- -> waited`); others indent.
            let on_gather_line =
                gather_line.is_some() && stmt_start_line(stmt, self.line_starts) == gather_line;
            let depth = gather_depth + u32::from(!on_gather_line);
            self.walk_stmt(stmt, depth, gather_depth);
        }
    }

    fn walk_stmt(&mut self, stmt: &brink_ir::Stmt, depth: u32, gather_depth: u32) {
        match stmt {
            brink_ir::Stmt::Content(content) => {
                if let Some(ptr) = &content.ptr {
                    self.set(ptr.text_range(), depth);
                }
            }
            brink_ir::Stmt::Divert(divert) => {
                if let Some(ptr) = &divert.ptr {
                    self.set(ptr.text_range(), depth);
                }
            }
            brink_ir::Stmt::TunnelCall(tc) => {
                self.set(tc.ptr.text_range(), depth);
            }
            brink_ir::Stmt::ThreadStart(ts) => {
                self.set(ts.ptr.text_range(), depth);
            }
            brink_ir::Stmt::TempDecl(td) => {
                self.set(td.ptr.text_range(), depth);
            }
            brink_ir::Stmt::Assignment(a) => {
                self.set(a.ptr.text_range(), depth);
            }
            brink_ir::Stmt::Return(r) => {
                if let Some(ptr) = &r.ptr {
                    self.set(ptr.text_range(), depth);
                }
            }
            brink_ir::Stmt::ChoiceSet(cs) => self.walk_choices(cs, depth, gather_depth),
            brink_ir::Stmt::LabeledBlock(block) => {
                // A gather's line, and its body one level deeper. One without
                // a label ends the choices before it, which set its line.
                let gather_depth = match &block.label {
                    Some(label) => {
                        self.set(label.range, depth);
                        self.set_gather(self.line_of(label.range), depth);
                        depth
                    }
                    None => gather_depth,
                };
                for stmt in &block.stmts {
                    self.walk_stmt(stmt, gather_depth + 1, gather_depth);
                }
            }
            brink_ir::Stmt::Conditional(cond) => {
                self.set(cond.ptr.text_range(), depth);
                for branch in &cond.branches {
                    self.walk_block(&branch.body, depth + 1);
                }
            }
            brink_ir::Stmt::Sequence(seq) => {
                self.set(seq.ptr.text_range(), depth);
                for branch in &seq.branches {
                    self.walk_block(&branch.body, depth + 1);
                }
            }
            // T1b `~ { … }` blocks (docs/t1b-surface-spec.md §2, brink
            // extension): the `~ {` line's own depth (i.e. where the block sits
            // relative to the surrounding knot/choice/gather structure) is
            // that of the line before it in the same body, as for
            // `ExprStmt` (see `finish`) — HIR doesn't tag it directly. Indentation
            // of the block's *internals* (nested statements, `if`/`while`/`for`
            // bodies) is computed separately at the CST level by
            // `render_logic_block` (#573), not through this depth map.
            // `~ await <cond>` (docs/flow-suspension-spec.md §3) is a logic line
            // like `TempDecl`/`Assignment` — its own line depth is inherited from
            // context, so tag its range at the current depth.
            brink_ir::Stmt::Await(a) => {
                self.set(a.ptr.text_range(), depth);
            }
            // Issue #2108: `AttachElement`/`EndElementRun` are synthesized by
            // attach-mode claim rewriting, not produced by parsing source
            // directly — same "inherited from context, nothing to tag" posture
            // as `ExprStmt`/`EndOfLine`/`LogicBlock` above.
            brink_ir::Stmt::ExprStmt(_)
            | brink_ir::Stmt::EndOfLine
            | brink_ir::Stmt::LogicBlock(_)
            | brink_ir::Stmt::AttachElement(_)
            | brink_ir::Stmt::EndElementRun
            | brink_ir::Stmt::Include(_) => {}
        }
    }
}

/// Get the source line of the first token in a statement, if available.
fn stmt_start_line(stmt: &brink_ir::Stmt, line_starts: &[usize]) -> Option<usize> {
    let range = match stmt {
        brink_ir::Stmt::Content(c) => c.ptr.as_ref()?.text_range(),
        brink_ir::Stmt::Divert(d) => d.ptr.as_ref()?.text_range(),
        brink_ir::Stmt::TunnelCall(tc) => tc.ptr.text_range(),
        brink_ir::Stmt::ThreadStart(ts) => ts.ptr.text_range(),
        brink_ir::Stmt::TempDecl(td) => td.ptr.text_range(),
        brink_ir::Stmt::Assignment(a) => a.ptr.text_range(),
        brink_ir::Stmt::Return(r) => r.ptr.as_ref()?.text_range(),
        brink_ir::Stmt::ChoiceSet(cs) => cs.choices.first()?.ptr.text_range(),
        brink_ir::Stmt::LabeledBlock(b) => b.label.as_ref()?.range,
        brink_ir::Stmt::Conditional(c) => c.ptr.text_range(),
        brink_ir::Stmt::Sequence(s) => s.ptr.text_range(),
        // Issue #2108: `AttachElement`/`EndElementRun` are synthesized,
        // never produced by parsing source — no line of their own to
        // report, same as `ExprStmt`/`EndOfLine`.
        brink_ir::Stmt::ExprStmt(_)
        | brink_ir::Stmt::EndOfLine
        | brink_ir::Stmt::AttachElement(_)
        | brink_ir::Stmt::EndElementRun
        | brink_ir::Stmt::Include(_) => return None,
        brink_ir::Stmt::LogicBlock(lb) => lb.ptr.text_range(),
        brink_ir::Stmt::Await(a) => a.ptr.text_range(),
    };
    let offset: usize = range.start().into();
    Some(line_for_offset(line_starts, offset))
}

/// Does `text` start with a declaration, which is always at depth 0?
fn starts_with_declaration(text: &str) -> bool {
    let line = text
        .lines()
        .next()
        .unwrap_or_default()
        .trim_start_matches(is_spacing);
    ["VAR ", "CONST ", "LIST ", "INCLUDE ", "EXTERNAL "]
        .iter()
        .any(|keyword| line.starts_with(keyword))
}

/// The depth of each of the `lines` of a section whose text is at `depth`.
///
/// A line that the HIR says nothing about, such as a comment or `~ f()`, gets
/// the depth of the line before it. If there is none, or a declaration is in
/// between, it gets the depth of the line after it.
fn fill_depths(
    lines: &[Option<u32>],
    depth: u32,
    is_declaration: impl Fn(usize) -> bool,
) -> Vec<u32> {
    let mut depths = lines.to_vec();
    let mut fill = |line: usize, near: &mut Option<u32>| {
        if is_declaration(line) {
            *near = None;
        } else if depths[line].is_some() {
            *near = depths[line];
        } else {
            depths[line] = *near;
        }
    };
    let mut before = None;
    (0..lines.len()).for_each(|line| fill(line, &mut before));
    let mut after = None;
    (0..lines.len())
        .rev()
        .for_each(|line| fill(line, &mut after));
    depths.into_iter().map(|d| d.unwrap_or(depth)).collect()
}
