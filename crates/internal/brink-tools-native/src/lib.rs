//! The parts of the editor tools that read and write `.brink` text
//! (`docs/editor-tools-plan.md`).

mod calls;
mod format;

use brink_ir::source_tools::{CallSite, FormatError, SourceTools};
use rowan::{GreenNode, TextRange};

/// The editor tools' text side for `.brink`.
pub struct NativeTools;

impl SourceTools for NativeTools {
    fn calls(&self, tree: &GreenNode, range: TextRange) -> Vec<CallSite> {
        calls::calls(tree, range)
    }

    fn format(&self, source: &str, indent: &str) -> Result<String, FormatError> {
        format::format(source, indent)
    }
}
