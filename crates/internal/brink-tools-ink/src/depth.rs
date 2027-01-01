//! Depth/indent computation: build a map from source line number to
//! indentation depth by walking the lowered HIR tree.
//!
//! This stage runs first in the [`crate::format`] pipeline — its output
//! (`depth_map`) is consumed by line classification, which folds the depth
//! into each [`crate::classify::ClassifiedLine`].

use brink_ir::hir::spacing::is_spacing;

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
    hir_file: &brink_ir::HirFile,
) -> Vec<u32> {
    // `None` is a line that the HIR says nothing about.
    let mut depth_map: Vec<Option<u32>> = vec![None; line_starts.len()];
    let line_of = |range: rowan::TextRange| line_for_offset(line_starts, range.start().into());

    // Root content (before first knot) — depth 0.
    walk_block_for_depth(&hir_file.root_content, 0, line_starts, &mut depth_map);
    let mut sections = vec![Section { start: 0, depth: 0 }];
    let mut headers = Vec::new();

    for knot in &hir_file.knots {
        // Knot header is at depth 0.
        // Knot body content is at depth 1.
        let start = line_of(knot.ptr.text_range());
        sections.push(Section { start, depth: 1 });
        headers.push(start);
        walk_block_for_depth(&knot.body, 1, line_starts, &mut depth_map);

        for stitch in &knot.stitches {
            // Stitch header at depth 1 (inside knot).
            set_depth_for_range(stitch.ptr.text_range(), 1, line_starts, &mut depth_map);
            // Stitch body content is at depth 2.
            sections.push(Section {
                start: line_of(stitch.ptr.text_range()),
                depth: 2,
            });
            walk_block_for_depth(&stitch.body, 2, line_starts, &mut depth_map);
        }
    }

    sections.sort_by_key(|section| section.start);
    let ends: Vec<usize> = sections.iter().skip(1).map(|next| next.start).collect();
    let mut depths = Vec::with_capacity(depth_map.len());
    for (section, end) in sections
        .iter()
        .zip(ends.into_iter().chain([depth_map.len()]))
    {
        let is_declaration =
            |line: usize| starts_with_declaration(&source[line_starts[section.start + line]..]);
        let lines = &depth_map[section.start..end];
        depths.extend(fill_depths(lines, section.depth, is_declaration));
    }
    // Only now, since the text after a header is deeper than the header.
    for header in headers {
        depths[header] = 0;
    }
    depths
}

/// Walk a Block recursively, setting depth for lines that correspond to
/// source spans in the HIR.
fn walk_block_for_depth(
    block: &brink_ir::Block,
    depth: u32,
    line_starts: &[usize],
    depth_map: &mut [Option<u32>],
) {
    walk_block_for_depth_ctx(block, depth, depth, line_starts, depth_map);
}

fn walk_block_for_depth_ctx(
    block: &brink_ir::Block,
    depth: u32,
    gather_depth: u32,
    line_starts: &[usize],
    depth_map: &mut [Option<u32>],
) {
    if let Some(label) = &block.label {
        set_depth_for_range(label.range, depth, line_starts, depth_map);
    }
    for stmt in &block.stmts {
        walk_stmt_for_depth(stmt, depth, gather_depth, line_starts, depth_map);
    }
}

fn walk_stmt_for_depth(
    stmt: &brink_ir::Stmt,
    depth: u32,
    gather_depth: u32,
    line_starts: &[usize],
    depth_map: &mut [Option<u32>],
) {
    match stmt {
        brink_ir::Stmt::Content(content) => {
            if let Some(ptr) = &content.ptr {
                set_depth_for_range(ptr.text_range(), depth, line_starts, depth_map);
            }
        }
        brink_ir::Stmt::Divert(divert) => {
            if let Some(ptr) = &divert.ptr {
                set_depth_for_range(ptr.text_range(), depth, line_starts, depth_map);
            }
        }
        brink_ir::Stmt::TunnelCall(tc) => {
            set_depth_for_range(tc.ptr.text_range(), depth, line_starts, depth_map);
        }
        brink_ir::Stmt::ThreadStart(ts) => {
            set_depth_for_range(ts.ptr.text_range(), depth, line_starts, depth_map);
        }
        brink_ir::Stmt::TempDecl(td) => {
            set_depth_for_range(td.ptr.text_range(), depth, line_starts, depth_map);
        }
        brink_ir::Stmt::Assignment(a) => {
            set_depth_for_range(a.ptr.text_range(), depth, line_starts, depth_map);
        }
        brink_ir::Stmt::Return(r) => {
            if let Some(ptr) = &r.ptr {
                set_depth_for_range(ptr.text_range(), depth, line_starts, depth_map);
            }
        }
        brink_ir::Stmt::ChoiceSet(cs) => {
            for choice in &cs.choices {
                set_depth_for_range(choice.ptr.text_range(), depth, line_starts, depth_map);
                walk_block_for_depth(&choice.body, depth + 1, line_starts, depth_map);
            }
            // Continuation gather pops back to the gather depth that started
            // this weave. The gather line (label or first stmt if unlabeled)
            // is at gather_depth; subsequent body content is indented deeper.
            let gather_line = cs
                .continuation
                .label
                .as_ref()
                .map(|l| {
                    let offset: usize = l.range.start().into();
                    line_for_offset(line_starts, offset)
                })
                .or_else(|| {
                    cs.continuation
                        .stmts
                        .first()
                        .and_then(|s| stmt_start_line(s, line_starts))
                });
            if let Some(label) = &cs.continuation.label {
                set_depth_for_range(label.range, gather_depth, line_starts, depth_map);
            }
            for stmt in &cs.continuation.stmts {
                let stmt_line = stmt_start_line(stmt, line_starts);
                // Stmts on the same line as the gather marker stay at
                // gather_depth (e.g. `- -> waited`); others indent.
                let d = if gather_line.is_some() && stmt_line == gather_line {
                    gather_depth
                } else {
                    gather_depth + 1
                };
                walk_stmt_for_depth(stmt, d, gather_depth, line_starts, depth_map);
            }
        }
        brink_ir::Stmt::LabeledBlock(block) => {
            // Gather line at current depth; body content indented one level.
            if let Some(label) = &block.label {
                set_depth_for_range(label.range, depth, line_starts, depth_map);
            }
            for stmt in &block.stmts {
                walk_stmt_for_depth(stmt, depth + 1, depth, line_starts, depth_map);
            }
        }
        brink_ir::Stmt::Conditional(cond) => {
            set_depth_for_range(cond.ptr.text_range(), depth, line_starts, depth_map);
            for branch in &cond.branches {
                walk_block_for_depth(&branch.body, depth + 1, line_starts, depth_map);
            }
        }
        brink_ir::Stmt::Sequence(seq) => {
            set_depth_for_range(seq.ptr.text_range(), depth, line_starts, depth_map);
            for branch in &seq.branches {
                walk_block_for_depth(&branch.body, depth + 1, line_starts, depth_map);
            }
        }
        // T1b `~ { … }` blocks (docs/t1b-surface-spec.md §2, brink
        // extension): the `~ {` line's own depth (i.e. where the block sits
        // relative to the surrounding knot/choice/gather structure) is
        // inherited from context by `propagate_depth`, same as
        // `ExprStmt`/`EndOfLine` — HIR doesn't tag it directly. Indentation
        // of the block's *internals* (nested statements, `if`/`while`/`for`
        // bodies) is computed separately at the CST level by
        // `render_logic_block` (#573), not through this depth map.
        // `~ await <cond>` (docs/flow-suspension-spec.md §3) is a logic line
        // like `TempDecl`/`Assignment` — its own line depth is inherited from
        // context, so tag its range at the current depth.
        brink_ir::Stmt::Await(a) => {
            set_depth_for_range(a.ptr.text_range(), depth, line_starts, depth_map);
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

fn set_depth_for_range(
    range: rowan::TextRange,
    depth: u32,
    line_starts: &[usize],
    depth_map: &mut [Option<u32>],
) {
    let offset: usize = range.start().into();
    let line = line_for_offset(line_starts, offset);
    if line < depth_map.len() {
        depth_map[line] = depth_map[line].max(Some(depth));
    }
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
