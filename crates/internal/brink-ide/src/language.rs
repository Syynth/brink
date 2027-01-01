//! The one place in this crate that picks a language's own code for a file.

use brink_db::{Language, ProjectDb};
use brink_ir::FileId;
use brink_ir::source_tools::{Arguments, CallSite, Level, SourceTools};
use rowan::TextRange;

/// The text side of the editor tools, for the file at `path`.
pub(crate) fn source_tools(path: &str) -> &'static dyn SourceTools {
    match Language::of(path) {
        Language::Ink => &brink_tools_ink::InkTools,
        Language::Native => &brink_tools_native::NativeTools,
    }
}

/// What the language calls a declaration.
pub(crate) fn noun(language: Language, level: Level, is_function: bool) -> &'static str {
    match (language, level) {
        (Language::Ink, Level::Top) => "knot",
        (Language::Ink, Level::Nested) => "stitch",
        (Language::Native, _) if is_function => "function",
        (Language::Native, Level::Top) => "flow",
        (Language::Native, Level::Nested) => "nested flow",
    }
}

/// What the language calls several declarations in another one.
pub(crate) fn nested_plural(language: Language) -> &'static str {
    match language {
        Language::Ink => "stitches",
        Language::Native => "nested flows",
    }
}

/// Every call in `file` that touches `range`. None if the file isn't loaded.
pub(crate) fn calls(db: &ProjectDb, file: FileId, range: TextRange) -> Vec<CallSite> {
    match (db.file_path(file), db.syntax_tree(file)) {
        (Some(path), Some(tree)) => source_tools(path).calls(tree, range),
        _ => Vec::new(),
    }
}

/// What is written after the name at `callee` in `file`.
pub(crate) fn arguments(db: &ProjectDb, file: FileId, callee: TextRange) -> Option<Arguments> {
    source_tools(db.file_path(file)?).arguments(db.syntax_tree(file)?, callee)
}
