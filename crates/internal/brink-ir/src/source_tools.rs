//! What a language gives the editor tools.
//!
//! A tool that needs more than the HIR decides what to do in `brink-ide`, once
//! for both languages, and leaves the text of the file to the language. This is
//! the list of what it leaves to it. `brink-tools-ink` and `brink-tools-native`
//! each provide all of it, so leaving something out of one doesn't compile.
//! See `docs/editor-tools-plan.md`.

use std::fmt;

/// The text side of the editor tools, for one language.
pub trait SourceTools: Sync {
    /// `source`, laid out the standard way. `indent` is one level of
    /// indentation.
    ///
    /// # Errors
    ///
    /// [`FormatError`] if `source` can't be laid out without guessing.
    fn format(&self, source: &str, indent: &str) -> Result<String, FormatError>;
}

/// Why a file was not formatted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FormatError {
    /// The file has syntax errors, so where its blocks end is a guess.
    SyntaxErrors,
}

impl fmt::Display for FormatError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::SyntaxErrors => f.write_str("it has syntax errors"),
        }
    }
}

impl std::error::Error for FormatError {}
