//! `E024` for `-> x` used as a value when `x` is a variable (issue #3776).
//!
//! `-> x` as a value names a place in the story. A variable that holds one is
//! already the value, so it is written `x`. ink refuses the arrow there too:
//! `Since 'x' is a variable, it shouldn't be preceded by '->' here.`
//!
//! `->-> x` is a divert, not a value, although the HIR spells it the same way.

use brink_ir::hir::visit::{self, HirVisitor};
use brink_ir::{
    Diagnostic, DiagnosticCode, Expr, FileId, HirFile, ResolutionMap, Stmt, SymbolIndex, SymbolKind,
};
use rowan::TextRange;

use crate::determinism::LookupSet;
use crate::temp_dominance::{LocalRefs, tunnel_return_target};

pub(crate) fn check(
    file: FileId,
    hir: &HirFile,
    resolutions: &ResolutionMap,
    index: &SymbolIndex,
    locals: &LocalRefs,
) -> Vec<Diagnostic> {
    let globals = resolutions
        .iter()
        .filter(|r| {
            r.file == file
                && index.symbols.get(&r.target).is_some_and(|info| {
                    matches!(info.kind, SymbolKind::Variable | SymbolKind::Constant)
                })
        })
        .map(|r| r.range)
        .collect();
    let mut v = DivertValues {
        file,
        globals,
        locals,
        diverts: LookupSet::new(),
        out: Vec::new(),
    };
    visit::visit_with_decl_initializers(hir, &mut v);
    v.out
}

struct DivertValues<'a> {
    file: FileId,
    globals: LookupSet<TextRange>,
    locals: &'a LocalRefs,
    /// Targets of `->->`, which come up as expressions too.
    diverts: LookupSet<TextRange>,
    out: Vec<Diagnostic>,
}

impl HirVisitor for DivertValues<'_> {
    fn visit_exprs(&self) -> bool {
        true
    }

    fn enter_stmt(&mut self, stmt: &Stmt) {
        if let Some(p) = tunnel_return_target(stmt) {
            self.diverts.insert(p.range);
        }
    }

    fn enter_expr(&mut self, expr: &Expr) {
        let Expr::DivertTarget(p) = expr else { return };
        if self.diverts.contains(&p.range)
            || !(self.globals.contains(&p.range) || self.locals.contains(p.range))
        {
            return;
        }
        let name = p
            .segments
            .iter()
            .map(|s| s.text.as_str())
            .collect::<Vec<_>>()
            .join(".");
        self.out.push(Diagnostic {
            file: self.file,
            range: p.range,
            message: format!(
                "{}: `{name}` is a variable, so write `{name}` without `->` to use the target \
                 it holds",
                DiagnosticCode::E024.title(),
            ),
            code: DiagnosticCode::E024,
        });
    }
}
