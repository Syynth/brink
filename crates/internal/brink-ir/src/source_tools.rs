//! What a language gives the editor tools.
//!
//! A tool that needs more than the HIR decides what to do in `brink-ide`, once
//! for both languages, and leaves the text of the file to the language. This is
//! the list of what it leaves to it. `brink-tools-ink` and `brink-tools-native`
//! each provide all of it, so leaving something out of one doesn't compile.
//! See `docs/editor-tools-plan.md`.

use std::fmt;

use rowan::{GreenNode, TextRange, TextSize};

/// The text side of the editor tools, for one language.
///
/// `tree` is the file's syntax tree from `brink_db::ProjectDb::syntax_tree`, in
/// the form that no language owns.
pub trait SourceTools: Sync {
    /// Every call that touches `range`: of a function, and of a knot or flow that
    /// a divert passes arguments to. A divert without arguments counts too.
    fn calls(&self, tree: &GreenNode, range: TextRange) -> Vec<CallSite>;

    /// `source`, laid out the standard way. `indent` is one level of
    /// indentation.
    ///
    /// # Errors
    ///
    /// [`FormatError`] if `source` can't be laid out without guessing.
    fn format(&self, source: &str, indent: &str) -> Result<String, FormatError>;
}

/// A call, and where its parts are in the file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CallSite {
    /// What is called, as the symbol index spells it (`knot.stitch`).
    pub callee: String,
    /// Where the callee is written.
    pub name: TextRange,
    pub args: Vec<Argument>,
    /// Just inside the opening parenthesis, if there is one.
    pub inside: Option<TextSize>,
}

/// An argument as it is written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Argument {
    pub text: String,
    pub range: TextRange,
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
