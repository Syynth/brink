use brink_syntax::ast::{self, AstNode};

use crate::Stmt;
use crate::provenance::NodeClass;

use super::super::context::{LowerScope, LowerSink, Lowered};
use super::super::divert::LowerDivert;
use super::LowerBody;
use super::helpers::{line_ends_with_glue, lower_line_content, lower_tags};

/// Structured output from lowering a [`ast::ContentLine`].
pub struct ContentLineOutput {
    /// What the line shows: one `Content`, or several statements when a
    /// multi-line `{…}` splits it. Empty for a bare divert or an empty line.
    pub content: Vec<Stmt>,
    /// The divert at the end of the line.
    pub divert: Option<Stmt>,
    pub ends_with_glue: bool,
}

impl LowerBody for ast::ContentLine {
    type Output = ContentLineOutput;

    fn lower_body(
        &self,
        scope: &LowerScope,
        sink: &mut impl LowerSink,
    ) -> Lowered<ContentLineOutput> {
        let tags = lower_tags(self.tags(), scope, sink);
        let content = lower_line_content(
            self.mixed_content().as_ref().map(AstNode::syntax),
            tags,
            Some(scope.prov(NodeClass::Content, self.syntax())),
            scope,
            sink,
        );
        let divert = self
            .divert()
            .and_then(|dn| dn.lower_divert(scope, sink).ok());
        Ok(ContentLineOutput {
            ends_with_glue: line_ends_with_glue(&content),
            content,
            divert,
        })
    }
}
