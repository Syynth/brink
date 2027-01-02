use brink_syntax::ast::{self, AstNode};

use brink_ir::Stmt;
use brink_ir::provenance::NodeClass;

use super::super::context::{LowerScope, LowerSink, Lowered};
use super::super::divert::lower_line_diverts;
use super::LowerBody;
use super::helpers::{line_needs_eol, lower_line_content, lower_tags};
use brink_ir::hir::spacing::{keep_space_before_tags, spring_before_divert};

/// Structured output from lowering a [`ast::ContentLine`].
pub struct ContentLineOutput {
    /// What the line shows: one `Content`, or several statements when a
    /// multi-line `{…}` splits it. Empty for a bare divert or an empty line.
    pub content: Vec<Stmt>,
    /// The diverts at the end of the line.
    pub diverts: Vec<Stmt>,
    pub needs_eol: bool,
}

impl LowerBody for ast::ContentLine {
    type Output = ContentLineOutput;

    fn lower_body(
        &self,
        scope: &LowerScope,
        sink: &mut impl LowerSink,
    ) -> Lowered<ContentLineOutput> {
        let tags = lower_tags(self.tags(), scope, sink);
        let mut content = lower_line_content(
            self.mixed_content().as_ref().map(AstNode::syntax),
            tags,
            Some(scope.prov(NodeClass::Content, self.syntax())),
            scope,
            sink,
        );
        if let Some(Stmt::Content(last)) = content.last_mut() {
            let tags = self.tags();
            let tags = tags.as_ref().map(AstNode::syntax);
            keep_space_before_tags(&mut last.parts, tags, scope.layout);
        }
        let diverts = lower_line_diverts(self.syntax(), scope, sink);
        let needs_eol = line_needs_eol(&content, &diverts, scope.layout);
        if !diverts.is_empty()
            && let Some(Stmt::Content(last)) = content.last()
        {
            content.extend(spring_before_divert(&last.parts, &last.tags));
        }
        Ok(ContentLineOutput {
            content,
            diverts,
            needs_eol,
        })
    }
}
