//! Literal expression lowering: integers, floats, booleans, strings.

use brink_syntax::SyntaxKind;
use brink_syntax::ast::{self, AstNode};

use brink_ir::hir::integer::integer_literal;
use brink_ir::{DiagnosticCode, Expr, FloatBits};

use super::super::context::{LowerScope, LowerSink, Lowered};
use super::super::helpers::lower_string_lit;
use super::LowerExpr;

// ─── Literals ───────────────────────────────────────────────────────

impl LowerExpr for ast::IntegerLit {
    fn lower_expr(&self, _scope: &LowerScope, sink: &mut impl LowerSink) -> Lowered<Expr> {
        let range = self.syntax().text_range();
        let Some(digits) = self.value_token() else {
            return Err(sink.diagnose(range, DiagnosticCode::E015));
        };
        let parent = self.syntax().parent().and_then(ast::PrefixExpr::cast);
        let under_minus = parent
            .and_then(|prefix| prefix.op_token())
            .is_some_and(|op| op.kind() == SyntaxKind::MINUS);
        integer_literal(digits.text(), under_minus)
            .map(Expr::Int)
            .ok_or_else(|| sink.diagnose(range, DiagnosticCode::E200))
    }
}

impl LowerExpr for ast::FloatLit {
    fn lower_expr(&self, _scope: &LowerScope, sink: &mut impl LowerSink) -> Lowered<Expr> {
        let range = self.syntax().text_range();
        match self.value() {
            Some(v) => Ok(Expr::Float(FloatBits::from_f64(v))),
            None => Err(sink.diagnose(range, DiagnosticCode::E015)),
        }
    }
}

impl LowerExpr for ast::BooleanLit {
    fn lower_expr(&self, _scope: &LowerScope, sink: &mut impl LowerSink) -> Lowered<Expr> {
        let range = self.syntax().text_range();
        match self.value() {
            Some(v) => Ok(Expr::Bool(v)),
            None => Err(sink.diagnose(range, DiagnosticCode::E015)),
        }
    }
}

impl LowerExpr for ast::StringLit {
    fn lower_expr(&self, scope: &LowerScope, sink: &mut impl LowerSink) -> Lowered<Expr> {
        Ok(Expr::String(lower_string_lit(self, scope, sink)))
    }
}
