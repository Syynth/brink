//! The parts of the editor tools that read and write `.brink` text
//! (`docs/editor-tools-plan.md`).

mod body;
mod calls;
mod format;

use brink_ir::source_tools::{
    Body, CallForm, CallSite, Cut, Declaration, FormatError, SourceTools,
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

    fn format(&self, source: &str, indent: &str) -> Result<String, FormatError> {
        format::format(source, indent)
    }
}
