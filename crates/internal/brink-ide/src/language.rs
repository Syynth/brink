//! The one place in this crate that picks a language's own code for a file.

use brink_db::Language;
use brink_ir::source_tools::SourceTools;

/// The text side of the editor tools, for the file at `path`.
pub(crate) fn source_tools(path: &str) -> &'static dyn SourceTools {
    match Language::of(path) {
        Language::Ink => &brink_tools_ink::InkTools,
        Language::Native => &brink_tools_native::NativeTools,
    }
}
