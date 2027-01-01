//! The parts of the editor tools that read and write `.brink` text
//! (`docs/editor-tools-plan.md`).

mod body;
mod calls;
mod format;
mod region;

use brink_ir::Diagnostic;
use brink_ir::source_tools::{
    Arguments, Body, CallForm, CallSite, Cut, Declaration, FormatError, Level, Region, Rewrite,
    SourceTools,
};
use rowan::{GreenNode, TextRange};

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
    fn fix(&self, _source: &str, _tree: &GreenNode, _problem: &Diagnostic) -> Option<Rewrite> {
        None
    }

    fn format(&self, source: &str, indent: &str) -> Result<String, FormatError> {
        format::format(source, indent)
    }
}
