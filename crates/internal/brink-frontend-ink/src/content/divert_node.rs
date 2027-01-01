use brink_syntax::ast;

use brink_ir::Stmt;

use super::super::context::{LowerScope, LowerSink, Lowered};
use super::super::divert::LowerDivert;
use super::LowerBody;

impl LowerBody for ast::DivertNode {
    type Output = Vec<Stmt>;

    fn lower_body(&self, scope: &LowerScope, sink: &mut impl LowerSink) -> Lowered<Vec<Stmt>> {
        self.lower_divert(scope, sink)
    }
}
