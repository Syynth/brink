//! `wrap_content_as_block` — wraps content-level children as a single-statement `Block`.

use brink_syntax::ast::{self, AstNode};

use brink_ir::provenance::NodeClass;
use brink_ir::{Block, Content, ContentPart, Stmt};

use super::super::content::{lower_content_node_children, lower_tags};
use super::super::context::{LowerScope, LowerSink};
use super::super::divert::lower_line_diverts;
use brink_ir::hir::spacing::{is_space_before_tags, keep_space_before_tags, spring_before_divert};

// ─── Wrap content as block ──────────────────────────────────────────

/// The space at a branch's start shows only after other text, so it is a
/// spring. A branch with nothing else keeps it as text.
fn lead_with_spring(mut parts: Vec<ContentPart>) -> Vec<ContentPart> {
    let alone = parts.len() == 1;
    if let Some(ContentPart::Text(text)) = parts.first_mut() {
        let rest = text.trim_start_matches(brink_ir::hir::spacing::is_spacing);
        if rest.len() < text.len() && !(alone && rest.is_empty()) {
            if rest.is_empty() {
                parts[0] = ContentPart::Spring;
            } else {
                *text = rest.to_string();
                parts.insert(0, ContentPart::Spring);
            }
        }
    }
    parts
}

/// Wrap content-level children as a single-statement `Block` (for inline branches).
pub fn wrap_content_as_block(
    node: &brink_syntax::SyntaxNode,
    scope: &LowerScope,
    sink: &mut impl LowerSink,
) -> Block {
    let mut parts = lead_with_spring(lower_content_node_children(node, scope, sink));

    let diverts = lower_line_diverts(node, scope, sink);

    let tags = node.children().find_map(ast::Tags::cast);
    if parts.is_empty() && is_space_before_tags(tags.as_ref().map(AstNode::syntax)) {
        parts.push(ContentPart::Spring);
    }
    keep_space_before_tags(&mut parts, tags.as_ref().map(AstNode::syntax), scope.layout);
    let tags = lower_tags(tags, scope, sink);

    let mut stmts = Vec::new();
    if !parts.is_empty() || !tags.is_empty() {
        // `ptr: Some(...)`, not `None` (issue #3181) — `node`'s own range
        // (an inline conditional/sequence branch's content) was available
        // right here all along; same fix shape as `brink_frontend_ink::choice`'s
        // choice-region `ptr`. Guarded against an empty range the same way
        // (review finding, #3181): `parts`/`tags` non-empty here already
        // implies `node`'s range is non-empty (its children carry the
        // range), but stay defensive rather than relying on that
        // invariant — B0.3 admission's E124 rejects an empty range
        // unconditionally, and `None` is the honest fallback.
        let ptr = if node.text_range().is_empty() {
            None
        } else {
            Some(scope.prov(NodeClass::Content, node))
        };
        let spring = spring_before_divert(&parts, &tags);
        stmts.push(Stmt::Content(Content { ptr, parts, tags }));
        if !diverts.is_empty() {
            stmts.extend(spring);
        }
    }
    stmts.extend(diverts);
    if stmts.is_empty() {
        return Block::default();
    }
    let tail = brink_ir::tail_from_stmts(&stmts);
    Block {
        label: None,
        stmts,
        container_id: None,
        tail,
    }
}
