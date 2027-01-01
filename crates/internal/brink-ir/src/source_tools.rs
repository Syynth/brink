//! What a language gives the editor tools.
//!
//! A tool that needs more than the HIR decides what to do in `brink-ide`, once
//! for both languages, and leaves the text of the file to the language. This is
//! the list of what it leaves to it. `brink-tools-ink` and `brink-tools-native`
//! each provide all of it, so leaving something out of one doesn't compile.
//! See `docs/editor-tools-plan.md`.

use std::fmt;

use rowan::{GreenNode, NodeOrToken, SyntaxNode, TextRange, TextSize, TokenAtOffset};

/// The text side of the editor tools, for one language.
///
/// `tree` is the file's syntax tree from `brink_db::ProjectDb::syntax_tree`, in
/// the form that no language owns.
pub trait SourceTools: Sync {
    /// Every call that touches `range`: of a function, and of a knot or flow that
    /// a divert passes arguments to. A divert without arguments counts too.
    fn calls(&self, tree: &GreenNode, range: TextRange) -> Vec<CallSite>;

    /// What kind of body the whole lines in `lines` are in.
    ///
    /// # Errors
    ///
    /// [`Cut`] if they can't be taken out and replaced by one line.
    fn body_at(&self, tree: &GreenNode, lines: TextRange) -> Result<Body, Cut>;

    /// The text of a new top-level declaration.
    fn declaration(&self, new: &Declaration<'_>) -> String;

    /// The text of a call to `name`, which takes no arguments.
    fn call(&self, name: &str, form: CallForm) -> String;

    /// `source`, laid out the standard way. `indent` is one level of
    /// indentation.
    ///
    /// # Errors
    ///
    /// [`FormatError`] if `source` can't be laid out without guessing.
    fn format(&self, source: &str, indent: &str) -> Result<String, FormatError>;
}

/// How a body reads its lines.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Body {
    /// A line is text unless it is marked as something else.
    Prose,
    /// A line is a statement. Only `.brink` has these.
    Code,
}

/// Why lines can't be taken out of a file and replaced by one line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cut {
    /// They include the header of a knot or stitch.
    Header,
    /// They aren't inside a flow or function.
    Outside,
    /// They include only part of a block.
    Block,
    /// They include the value of the function or lambda around them.
    Value,
    /// They include only some of the choices that are offered together, or choices
    /// without what is under them or the gather that follows them, or the other way
    /// round.
    Choices,
}

impl fmt::Display for Cut {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Header => "selection crosses a knot or stitch header",
            Self::Outside => "selection isn't inside a flow or function",
            Self::Block => "selection cuts through a block",
            Self::Value => "selection has the value of the function it is in",
            Self::Choices => "selection separates choices that belong together",
        })
    }
}

impl std::error::Error for Cut {}

/// A declaration to write, without parameters.
#[derive(Debug, Clone, Copy)]
pub struct Declaration<'a> {
    pub kind: DeclarationKind,
    pub name: &'a str,
    /// The lines of the body, each with its line break, starting at the left
    /// margin.
    pub lines: &'a str,
    pub body: Body,
    /// One level of indentation.
    pub indent: &'a str,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeclarationKind {
    /// A knot or flow whose lines end by going somewhere else.
    Knot,
    /// A knot or flow that goes back to whoever called it.
    Tunnel,
    Function,
}

/// The form a call takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CallForm {
    /// Go there, on a line of its own.
    Divert,
    /// Go there and come back, on a line of its own.
    Tunnel,
    /// A function's output, as a line of text.
    Text,
    /// A call to a function, for what it does, in a body of this kind.
    Statement(Body),
}

/// The innermost node that is a `body`, has all of `range`, and has none of its
/// children cut in two by it. The `trivia` around a child isn't part of it.
pub fn body_around<L: rowan::Language>(
    root: &SyntaxNode<L>,
    range: TextRange,
    trivia: fn(L::Kind) -> bool,
    body: fn(L::Kind) -> bool,
) -> Option<SyntaxNode<L>> {
    // A comment over several lines is one token.
    let splits = |at| match root.token_at_offset(at) {
        TokenAtOffset::Single(token) => {
            token.text_range().start() < at && at < root.text_range().end()
        }
        _ => false,
    };
    if splits(range.start()) || splits(range.end()) {
        return None;
    }
    let mut found = None;
    let mut node = root.clone();
    loop {
        let children: Vec<_> = touched(&node, range, trivia).collect();
        let whole = children
            .iter()
            .filter_map(|child| extent(child, trivia))
            .all(|extent| range.contains_range(extent));
        if whole && body(node.kind()) {
            found = Some(node.clone());
        }
        match children.as_slice() {
            [NodeOrToken::Node(inner)] if whole || inner.text_range().contains_range(range) => {
                node = inner.clone();
            }
            _ => return found,
        }
    }
}

/// The children of `node` that `range` has at least a part of, without `trivia`.
pub fn touched<L: rowan::Language>(
    node: &SyntaxNode<L>,
    range: TextRange,
    trivia: fn(L::Kind) -> bool,
) -> impl Iterator<Item = rowan::SyntaxElement<L>> {
    node.children_with_tokens().filter(move |child| {
        extent(child, trivia)
            .and_then(|extent| extent.intersect(range))
            .is_some_and(|both| !both.is_empty())
    })
}

/// Where `element` is, without the `trivia` around it.
fn extent<L: rowan::Language>(
    element: &rowan::SyntaxElement<L>,
    trivia: fn(L::Kind) -> bool,
) -> Option<TextRange> {
    match element {
        NodeOrToken::Token(token) => (!trivia(token.kind())).then(|| token.text_range()),
        NodeOrToken::Node(node) => {
            let solid = |element: rowan::SyntaxElement<L>| {
                let token = element.into_token()?;
                (!trivia(token.kind())).then(|| token.text_range())
            };
            let first = node.descendants_with_tokens().find_map(solid)?;
            let mut last = node.last_token();
            while let Some(token) = &last
                && trivia(token.kind())
            {
                last = token.prev_token();
            }
            Some(first.cover(last?.text_range()))
        }
    }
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
