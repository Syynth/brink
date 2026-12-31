use brink_syntax::ast::{self, AstNode};

use brink_ir::{DiagnosticCode, Stmt, Tag};

use super::super::context::{LowerScope, LowerSink, Lowered};
use super::super::directive::{self, TagLineClass};
use super::super::divert::lower_line_diverts;
use super::LowerBody;
use super::helpers::{lower_tag, lower_tags};

pub struct TagLineOutput {
    pub tags: Vec<Tag>,
    pub diverts: Vec<Stmt>,
}

impl LowerBody for ast::TagLine {
    type Output = TagLineOutput;

    fn lower_body(&self, scope: &LowerScope, sink: &mut impl LowerSink) -> Lowered<TagLineOutput> {
        let tags = match directive::scan_tag_line(self) {
            TagLineClass::Plain => lower_tags(self.tags(), scope, sink),
            TagLineClass::Directives(_) => {
                // Erasure guarantee: a directive line never lowers to
                // content. Owners (VAR lookback, knot/stitch leading run)
                // read and validate it; anywhere else it's an error.
                if !directive::is_consumed_position(self) {
                    sink.diagnose(self.syntax().text_range(), DiagnosticCode::E045);
                }
                Vec::new()
            }
            TagLineClass::Mixed => {
                sink.diagnose(self.syntax().text_range(), DiagnosticCode::E047);
                // Keep the plain tags; the directive tags are dropped.
                self.tags().map_or_else(Vec::new, |t| {
                    t.tags()
                        .filter(|tag| directive::parse_directive_tag(tag).is_none())
                        .map(|tag| lower_tag(&tag, scope, sink))
                        .collect()
                })
            }
        };
        let diverts = lower_line_diverts(self.syntax(), scope, sink);
        Ok(TagLineOutput { tags, diverts })
    }
}
