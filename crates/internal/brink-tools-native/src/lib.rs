//! The parts of the editor tools that read and write `.brink` text
//! (`docs/editor-tools-plan.md`). So far that is the formatter.

mod format;

use brink_ir::source_tools::{FormatError, SourceTools};

/// The editor tools' text side for `.brink`.
pub struct NativeTools;

impl SourceTools for NativeTools {
    fn format(&self, source: &str, indent: &str) -> Result<String, FormatError> {
        format::format(source, indent)
    }
}
