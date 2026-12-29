//! `wrap_content_as_block` — wraps content-level children as a single-statement `Block`.

use brink_syntax::ast::{self, AstNode};

use crate::provenance::NodeClass;
use crate::{Block, Content, ContentPart, Stmt};

use super::super::content::{
    keep_space_before_tags, lower_content_node_children, lower_tags, spring_before_divert,
};
use super::super::context::{LowerScope, LowerSink};
use super::super::divert::LowerDivert;

// ─── Wrap content as block ──────────────────────────────────────────

/// The space at a branch's start shows only after other text, so it is a
/// spring. A branch with nothing else keeps it as text.
fn lead_with_spring(mut parts: Vec<ContentPart>) -> Vec<ContentPart> {
    let alone = parts.len() == 1;
    if let Some(ContentPart::Text(text)) = parts.first_mut() {
        let rest = text.trim_start();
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

    let divert_stmt = node
        .children()
        .find_map(ast::DivertNode::cast)
        .and_then(|dn| dn.lower_divert(scope, sink).ok());

    let tags = node.children().find_map(ast::Tags::cast);
    keep_space_before_tags(&mut parts, tags.as_ref().map(AstNode::syntax));
    let tags = lower_tags(tags, scope, sink);

    let mut stmts = Vec::new();
    if !parts.is_empty() || !tags.is_empty() {
        // `ptr: Some(...)`, not `None` (issue #3181) — `node`'s own range
        // (an inline conditional/sequence branch's content) was available
        // right here all along; same fix shape as `hir::lower::choice`'s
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
        if divert_stmt.is_some() {
            stmts.extend(spring);
        }
    }
    if let Some(d) = divert_stmt {
        stmts.push(d);
    }
    if stmts.is_empty() {
        return Block::default();
    }
    let tail = crate::tail_from_stmts(&stmts);
    Block {
        label: None,
        stmts,
        container_id: None,
        tail,
    }
}
