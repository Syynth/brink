//! `ListDecl` symbol declaration and lowering.

use brink_syntax::ast::{self, AstNode};
use brink_syntax::{SyntaxKind, SyntaxNode, SyntaxToken};

use super::super::context::{LowerScope, LowerSink, Lowered};
use super::super::directive::{DirectiveTarget, apply_scope_directives, directives_before};
use super::super::doc_comment::{DocPolicy, diagnose_doc_issues, parse_doc_comment};
use super::super::helpers::{make_name, name_from_ident};
use super::DeclareSymbols;
use brink_ir::hir::integer::integer;
use brink_ir::provenance::NodeClass;
use brink_ir::{DiagnosticCode, ListDecl, ListMember};

impl DeclareSymbols for ast::ListDecl {
    type Output = ListDecl;

    fn declare_and_lower(
        &self,
        scope: &LowerScope,
        sink: &mut impl LowerSink,
    ) -> Lowered<ListDecl> {
        let range = self.syntax().text_range();
        let ident = self
            .identifier()
            .ok_or_else(|| sink.diagnose(range, DiagnosticCode::E008))?;
        let name =
            name_from_ident(&ident).ok_or_else(|| sink.diagnose(range, DiagnosticCode::E008))?;
        let list_name_text = name.text.clone();
        let (doc, issues) = parse_doc_comment(self.syntax(), DocPolicy::VALUE);
        diagnose_doc_issues(issues, sink);

        let members: Vec<ListMember> = self.definition().map_or_default(|def| {
            def.members()
                .filter_map(|m| lower_list_member(&m, range, sink))
                .collect()
        });

        // `#@local` doesn't apply to LISTs (diagnosed if it attaches), but
        // `#@private`/`#@public` do (M-2: LISTs are importable, §2).
        let dirs = directives_before(self.syntax());
        let _ = apply_scope_directives(&dirs, DirectiveTarget::List, sink);
        let mut visibility = None;
        if let Some(vis) = super::super::directive::visibility_from_directives(&dirs, sink) {
            visibility = Some(vis);
        }
        let mut was = None;
        if let Some((old_name, was_range)) =
            super::super::directive::was_from_directives(&dirs, sink)
        {
            if old_name == list_name_text {
                sink.diagnose(was_range, DiagnosticCode::E095);
            } else {
                was = Some((old_name, was_range));
            }
        }

        Ok(ListDecl {
            ptr: scope.prov(NodeClass::ListDecl, self.syntax()),
            name,
            members,
            doc,
            visibility,
            was,
        })
    }
}

fn lower_list_member(
    m: &ast::ListMember,
    _parent_range: rowan::TextRange,
    sink: &mut impl LowerSink,
) -> Option<ListMember> {
    let range = m.syntax().text_range();
    if let Some(on) = m.on_member() {
        let name_text = on.name().or_else(|| {
            sink.diagnose(range, DiagnosticCode::E009);
            None
        })?;
        return Some(ListMember {
            name: make_name(name_text, range),
            value: member_value(on.value_token(), on.syntax(), sink),
            is_active: true,
        });
    }
    if let Some(off) = m.off_member() {
        let name_text = off.name().or_else(|| {
            sink.diagnose(range, DiagnosticCode::E009);
            None
        })?;
        return Some(ListMember {
            name: make_name(name_text, range),
            value: member_value(off.value_token(), off.syntax(), sink),
            is_active: false,
        });
    }
    sink.diagnose(range, DiagnosticCode::E009);
    None
}

/// The number after an item's `=`, if there is one.
fn member_value(
    digits: Option<SyntaxToken>,
    member: &SyntaxNode,
    sink: &mut impl LowerSink,
) -> Option<i32> {
    let digits = digits?;
    let minus = member
        .children_with_tokens()
        .filter_map(rowan::NodeOrToken::into_token)
        .find(|t| t.kind() == SyntaxKind::MINUS);
    let value = integer(digits.text(), minus.is_some());
    if value.is_none() {
        let start = minus.map_or(digits.text_range(), |m| m.text_range());
        sink.diagnose(start.cover(digits.text_range()), DiagnosticCode::E200);
    }
    value
}
