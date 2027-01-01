//! The parts of the editor tools that read and write `.brink` text
//! (`docs/editor-tools-plan.md`).

mod body;
mod calls;
mod format;
mod record;
mod region;
mod typing;

use brink_ir::source_tools::{
    Arguments, Body, CallForm, CallSite, ConvertTarget, Cut, Declaration, FormatError, Level,
    Region, Rewrite, SourceTools, Typing,
};
use brink_ir::{Diagnostic, SymbolKind};
use rowan::{GreenNode, TextRange, TextSize};

/// The editor tools' text side for `.brink`.
pub struct NativeTools;

impl SourceTools for NativeTools {
    fn calls(&self, tree: &GreenNode, range: TextRange) -> Vec<CallSite> {
        calls::calls(tree, range)
    }

    fn body_at(&self, tree: &GreenNode, lines: TextRange) -> Result<Body, Cut> {
        body::body_at(tree, lines)
    }

    fn region(&self, source: &str, tree: &GreenNode, declaration: TextRange) -> Option<Region> {
        region::region(source, tree, declaration)
    }

    fn relevel(&self, text: &str, _from: Level, to: Level, indent: &str) -> String {
        region::relevel(text, to, indent)
    }

    fn declaration(&self, new: &Declaration<'_>) -> String {
        body::declaration(new)
    }

    fn call(&self, name: &str, form: CallForm) -> String {
        match form {
            CallForm::Divert => format!("-> {name}"),
            CallForm::Tunnel => format!("-> {name} ->"),
            CallForm::Text => format!("{{{name}()}}"),
            CallForm::Statement(Body::Prose) => format!("~ {name}()"),
            CallForm::Statement(Body::Code) => format!("{name}();"),
        }
    }

    fn arguments(&self, tree: &GreenNode, callee: TextRange) -> Option<Arguments> {
        calls::arguments_after(tree, callee)
    }

    fn import(&self, module: &str, name: &str) -> String {
        format!("use {module}::{name};")
    }

    // No problem that only `.brink` has can be fixed yet.
    fn fix(
        &self,
        _source: &str,
        _tree: &GreenNode,
        _problem: &Diagnostic,
    ) -> Option<(&'static str, Rewrite)> {
        None
    }

    fn typing(&self, source: &str, tree: &GreenNode, at: TextSize) -> Typing {
        typing::typing(source, tree, at)
    }

    // Choices and alternatives are only in the brackets of a choice point or an
    // alternation, so there is no marker that makes a line one of those.
    fn convert(&self, _line: &str, _to: ConvertTarget, _depth: u32) -> Option<Rewrite> {
        None
    }

    fn record_name(
        &self,
        source: &str,
        declaration: TextRange,
        _kind: SymbolKind,
        old_name: &str,
    ) -> Option<Rewrite> {
        Some(record::record_name(source, declaration, old_name))
    }

    fn format(&self, source: &str, indent: &str) -> Result<String, FormatError> {
        format::format(source, indent)
    }
}
