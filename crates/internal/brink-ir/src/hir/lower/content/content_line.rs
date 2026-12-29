use brink_syntax::ast::{self, AstNode};

use crate::Stmt;
use crate::provenance::NodeClass;

use super::super::context::{LowerScope, LowerSink, Lowered};
use super::super::divert::LowerDivert;
use super::LowerBody;
use super::helpers::{
    keep_space_before_tags, line_needs_eol, lower_line_content, lower_tags, spring_before_divert,
};

/// Structured output from lowering a [`ast::ContentLine`].
pub struct ContentLineOutput {
    /// What the line shows: one `Content`, or several statements when a
    /// multi-line `{…}` splits it. Empty for a bare divert or an empty line.
    pub content: Vec<Stmt>,
    /// The divert at the end of the line.
    pub divert: Option<Stmt>,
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
            keep_space_before_tags(&mut last.parts, self.tags().as_ref().map(AstNode::syntax));
        }
        let divert = self
            .divert()
            .and_then(|dn| dn.lower_divert(scope, sink).ok());
        let needs_eol = line_needs_eol(&content, divert.as_ref());
        if divert.is_some()
            && let Some(Stmt::Content(last)) = content.last()
        {
            content.extend(spring_before_divert(&last.parts, &last.tags));
        }
        Ok(ContentLineOutput {
            content,
            divert,
            needs_eol,
        })
    }
}
