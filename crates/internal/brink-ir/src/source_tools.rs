//! What a language gives the editor tools.
//!
//! A tool that needs more than the HIR decides what to do in `brink-ide`, once
//! for both languages, and leaves the text of the file to the language. This is
//! the list of what it leaves to it. `brink-tools-ink` and `brink-tools-native`
//! each provide all of it, so leaving something out of one doesn't compile.
//! See `docs/editor-tools-plan.md`.

use std::fmt;

use crate::{Diagnostic, SymbolKind};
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

    /// Where the knot, stitch, flow or function at `declaration` is. That is the
    /// range it has in the HIR. `None` if it can't be moved around.
    fn region(&self, source: &str, tree: &GreenNode, declaration: TextRange) -> Option<Region>;

    /// The text of a declaration's [`Region`], rewritten to go from one level to
    /// another. It starts with an empty line if there should be one above it.
    fn relevel(&self, text: &str, from: Level, to: Level, indent: &str) -> String;

    /// The text of a new top-level declaration.
    fn declaration(&self, new: &Declaration<'_>) -> String;

    /// The text of a call to `name`, which takes no arguments.
    fn call(&self, name: &str, form: CallForm) -> String;

    /// What is written after the name at `callee`: the arguments of a call, of a
    /// divert, or of `#fn(…)`. `None` if it has no list of them that is closed.
    fn arguments(&self, tree: &GreenNode, callee: TextRange) -> Option<Arguments>;

    /// The line that brings `name` in from `module`.
    fn import(&self, module: &str, name: &str) -> String;

    /// How to solve `problem`, if it is one that only this language can have, and
    /// what an editor calls that. It has to leave the story as it was.
    fn fix(
        &self,
        source: &str,
        tree: &GreenNode,
        problem: &Diagnostic,
    ) -> Option<(&'static str, Rewrite)>;

    /// What is being typed at `at`, if only this language has it.
    fn typing(&self, source: &str, tree: &GreenNode, at: TextSize) -> Typing;

    /// What makes `line` another kind of line, `depth` choices deep. The range is
    /// in `line`. `None` if that can't be done by changing one line.
    fn convert(&self, line: &str, to: ConvertTarget, depth: u32) -> Option<Rewrite>;

    /// Records, for older saves, that the declaration at `declaration` used to be
    /// called `old_name`. `None` if there is no place for that.
    fn record_name(
        &self,
        source: &str,
        declaration: TextRange,
        kind: SymbolKind,
        old_name: &str,
    ) -> Option<Rewrite>;

    /// `source`, laid out the standard way. `indent` is one level of
    /// indentation.
    ///
    /// # Errors
    ///
    /// [`FormatError`] if `source` can't be laid out without guessing.
    fn format(&self, source: &str, indent: &str) -> Result<String, FormatError>;
}

/// Where a declaration is in its file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Region {
    /// All of it, with its docs and annotations. Whole lines, if it is on its own.
    pub lines: TextRange,
    /// What to take out to remove it. It can have an empty line more than `lines`.
    pub cut: TextRange,
    /// Where another declaration can be added at the end of it, if it can hold any.
    pub inside: Option<Inside>,
}

/// The end of a declaration's body.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Inside {
    pub at: TextSize,
    /// Nothing is in the body yet.
    pub is_empty: bool,
}

/// Where a declaration can be.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    /// A knot, or a flow in a file.
    Top,
    /// A stitch, or a flow in a flow.
    Nested,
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

/// Strip the common leading indentation from every non-blank line of `text`.
#[must_use]
pub fn dedent(text: &str) -> String {
    let common = text
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| line.len() - line.trim_start_matches([' ', '\t']).len())
        .min()
        .unwrap_or(0);
    text.split_inclusive('\n')
        .map(|line| {
            if line.trim().is_empty() {
                line.trim_start_matches([' ', '\t'])
            } else {
                &line[common..]
            }
        })
        .collect()
}

/// The start of the line `at` is on, if only blanks are before it there.
#[must_use]
pub fn line_start(source: &str, at: TextSize) -> TextSize {
    let before = &source[..usize::from(at)];
    let blanks = before.len() - before.trim_end_matches([' ', '\t']).len();
    let start = at - TextSize::try_from(blanks).unwrap_or_default();
    if before[..usize::from(start)].is_empty() || before[..usize::from(start)].ends_with('\n') {
        start
    } else {
        at
    }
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

/// The arguments of something, and where the list of them is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Arguments {
    pub list: Vec<Argument>,
    /// Between its parentheses. That of a `#fn(target, …)` starts after the target.
    pub range: TextRange,
}

/// Text to replace.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rewrite {
    pub range: TextRange,
    pub text: String,
}

/// What is being typed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Typing {
    /// The path of a file to include, which starts at `start`.
    IncludePath { start: TextSize },
    /// The first word of a cue, after its `@`.
    CueName,
    /// A statement, in a body of them.
    Code,
    /// Something else.
    Other,
}

/// What to convert a line to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConvertTarget {
    /// Plain text.
    Narrative,
    Choice {
        sticky: bool,
    },
    Gather,
    /// Text under a choice.
    ChoiceBody,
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
