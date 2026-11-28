//! What kind of text the caret is in, for the editor's editing decisions —
//! above all, which brackets and quotes close themselves as they are typed
//! (decision log 2026-11-28, "Brackets and quotes auto-close in code, not in
//! prose").
//!
//! The editor asks only when a pairable character is typed (or a closer
//! skipped, or a pair backspaced), and it asks about the text as it was
//! before that keystroke. So this reads the parse of the text as it stands,
//! synchronously, rather than the worker's analysis: the analysis trails the
//! text, and the case that matters most — the `"` that opens a line of
//! dialogue just typed onto a new line — is exactly the one it would not
//! have seen yet.
//!
//! An `.ink` file is cut with [`brink_syntax::segment_file`] and only the
//! knot the caret is in is parsed (tens of microseconds, whatever the
//! file's size — `tokens.rs` measures it). A `.brink` file has no segmenter
//! yet and is parsed whole, which is what its highlighter already pays per
//! keystroke.

use rowan::{Language, NodeOrToken, SyntaxNode, TextSize};

/// The kind of text at an offset.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    /// Logic: expressions, declarations, diverts, inline `{…}`.
    Code,
    /// Inside a string literal in code.
    String,
    /// Inside a comment.
    Comment,
    /// Narrative text.
    Prose,
    /// A choice's own text while the choice has no `[…]` yet, where a `[`
    /// opens the bracketed part (`* Hello[.] world`). A choice that already
    /// has one reads as [`Scope::Prose`]: ink allows one bracket pair.
    Choice,
}

impl Scope {
    /// The scope's name, as the editor's pairing rules list it.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Code => "code",
            Self::String => "string",
            Self::Comment => "comment",
            Self::Prose => "prose",
            Self::Choice => "choice",
        }
    }
}

/// The scope at byte `offset` of `source` — a `.brink` file when `native`,
/// an `.ink` file otherwise. An offset past the end reads as the end.
#[must_use]
pub fn scope_at(source: &str, offset: usize, native: bool) -> Scope {
    let offset = floor_char_boundary(source, offset.min(source.len()));
    if native {
        let parsed = brink_syntax_native::parse(source);
        return classify(&parsed.syntax(), offset, &Native);
    }
    // Only the knot (or stitch) the caret is in. Each segment parses to the
    // same nodes the whole file would give it (`segment.rs`).
    let segments = brink_syntax::segment_file(source);
    let at = u32::try_from(offset).unwrap_or(u32::MAX);
    let segment = segments
        .iter()
        .find(|s| u32::from(s.range.start()) <= at && at < u32::from(s.range.end()))
        .or_else(|| segments.last());
    let Some(segment) = segment else {
        return classify(&brink_syntax::parse(source).syntax(), offset, &Ink);
    };
    let start = u32::from(segment.lowered_range.start()) as usize;
    let end = u32::from(segment.lowered_range.end()) as usize;
    if offset < start || offset > end {
        return classify(&brink_syntax::parse(source).syntax(), offset, &Ink);
    }
    let parsed = brink_syntax::parse(&source[start..end]);
    classify(&parsed.syntax(), offset - start, &Ink)
}

fn floor_char_boundary(source: &str, mut offset: usize) -> usize {
    while offset > 0 && !source.is_char_boundary(offset) {
        offset -= 1;
    }
    offset
}

/// What one node or token says about the text inside it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Role {
    /// This node decides: the offset is in this scope.
    Is(Scope),
    /// A run of prose inside a line (`TEXT`): its parent decides (a
    /// choice's text, a line of prose, or a top-level declaration still
    /// being typed), and with no parent that does, it is prose.
    Inline,
    /// Says nothing; its parent decides.
    Transparent,
}

/// The per-surface half: which kinds are prose, choice text, strings,
/// comments, and which close the construct they end.
trait Surface {
    type L: Language;
    /// The role of a node, which may depend on its parent.
    fn node(&self, node: &SyntaxNode<Self::L>) -> Role;
    /// The scope the file's root gives a caret no node claims.
    fn root(&self) -> Scope;
    /// Whether a token is a comment.
    fn is_comment(&self, kind: <Self::L as Language>::Kind) -> bool;
    /// Whether a line comment, which a caret at its end still extends.
    fn is_line_comment(&self, kind: <Self::L as Language>::Kind) -> bool;
    /// Whether a token, as a node's last, ends that node so that a caret
    /// after it is outside: a newline, a closing bracket, a closing quote.
    fn closes(&self, kind: <Self::L as Language>::Kind) -> bool;
    /// Whether a node is a choice's bracketed part.
    fn is_bracket_part(&self, kind: <Self::L as Language>::Kind) -> bool;
    /// Whether a node is a choice.
    fn is_choice(&self, kind: <Self::L as Language>::Kind) -> bool;
}

fn classify<S: Surface>(root: &SyntaxNode<S::L>, offset: usize, surface: &S) -> Scope {
    let at = TextSize::try_from(offset).unwrap_or(TextSize::from(u32::MAX));

    // Comments are tokens. A caret strictly inside one is in it, and so is a
    // caret at a line comment's end (typing there extends it); a caret after
    // a block comment's `*/` is not.
    for token in root.token_at_offset(at) {
        let range = token.text_range();
        if surface.is_comment(token.kind())
            && range.start() < at
            && (at < range.end() || surface.is_line_comment(token.kind()))
        {
            return Scope::Comment;
        }
    }

    // The deepest node the caret is inside. A node whose last token closes
    // it (a newline, `}`, `)`, `]`, a string's closing quote) does not
    // contain a caret sitting right after that token.
    let mut node = root.clone();
    'descend: loop {
        for child in node.children() {
            let range = child.text_range();
            let inside = range.start() < at
                && (at < range.end() || (at == range.end() && !ends_closed(&child, surface)));
            if inside {
                node = child;
                continue 'descend;
            }
        }
        break;
    }

    let mut inline = false;
    let mut current = Some(node);
    while let Some(n) = current {
        match surface.node(&n) {
            Role::Is(Scope::Choice) => return choice_scope(&n, surface),
            Role::Is(scope) => return scope,
            Role::Inline => inline = true,
            Role::Transparent => {}
        }
        current = n.parent();
    }
    if inline { Scope::Prose } else { surface.root() }
}

/// A string literal is closed by its second quote; every other node by its
/// last token.
fn ends_closed<S: Surface>(node: &SyntaxNode<S::L>, surface: &S) -> bool {
    let Some(last) = node.last_token() else {
        return false;
    };
    if surface.node(node) == Role::Is(Scope::String) {
        // `"abc` (still being typed) is open; `"abc"` is closed.
        let quotes = node
            .children_with_tokens()
            .filter(|e| matches!(e, NodeOrToken::Token(t) if surface.closes(t.kind())))
            .count();
        return quotes >= 2 && surface.closes(last.kind());
    }
    surface.closes(last.kind())
}

/// Choice text closes `[` only while the choice has no bracketed part yet.
fn choice_scope<S: Surface>(node: &SyntaxNode<S::L>, surface: &S) -> Scope {
    let choice = node
        .ancestors()
        .find(|n| surface.is_choice(n.kind()))
        .unwrap_or_else(|| node.clone());
    if choice
        .children()
        .any(|part| surface.is_bracket_part(part.kind()))
    {
        Scope::Prose
    } else {
        Scope::Choice
    }
}

struct Ink;

impl Surface for Ink {
    type L = brink_syntax::InkLanguage;

    fn node(&self, node: &SyntaxNode<Self::L>) -> Role {
        use brink_syntax::SyntaxKind as K;
        match node.kind() {
            K::STRING_LIT => Role::Is(Scope::String),
            K::AUTHOR_WARNING => Role::Is(Scope::Comment),
            K::CHOICE
            | K::CHOICE_START_CONTENT
            | K::CHOICE_BRACKET_CONTENT
            | K::CHOICE_INNER_CONTENT => Role::Is(Scope::Choice),
            K::SOURCE_FILE
            | K::KNOT_DEF
            | K::KNOT_BODY
            | K::STITCH_DEF
            | K::STITCH_BODY
            | K::EMPTY_LINE
            | K::CONTENT_LINE
            | K::TAG_LINE
            | K::TAGS
            | K::TAG
            | K::GATHER
            | K::GATHER_DASHES
            | K::MULTILINE_BLOCK
            | K::SEQUENCE_WITH_ANNOTATION
            | K::INLINE_BRANCHES_SEQ
            | K::MULTILINE_BRANCHES_SEQ
            | K::MULTILINE_BRANCH_SEQ
            | K::BRANCH_CONTENT
            | K::CONDITIONAL_WITH_EXPR
            | K::BRANCHLESS_COND_BODY
            | K::ELSE_BRANCH
            | K::INLINE_BRANCHES_COND
            | K::MULTILINE_BRANCHES_COND
            | K::MULTILINE_CONDITIONAL
            | K::MULTILINE_BRANCH_COND
            | K::MULTILINE_BRANCH_BODY
            | K::IMPLICIT_SEQUENCE => Role::Is(Scope::Prose),
            K::INLINE_LOGIC
            | K::LOGIC_LINE
            | K::KNOT_HEADER
            | K::STITCH_HEADER
            | K::KNOT_PARAMS
            | K::VAR_DECL
            | K::CONST_DECL
            | K::LIST_DECL
            | K::EXTERNAL_DECL
            | K::INCLUDE_STMT
            | K::IMPORT_STMT
            | K::LABEL
            | K::CHOICE_CONDITION
            | K::DIVERT_NODE
            | K::RETURN_STMT
            | K::TEMP_DECL
            | K::ASSIGNMENT
            | K::INNER_EXPRESSION
            | K::STMT_BLOCK
            | K::ANNOTATION_LINE
            // Expressions are code wherever they sit: a conditional's
            // condition inside a branch that is prose.
            | K::PATH
            | K::PREFIX_EXPR
            | K::POSTFIX_EXPR
            | K::INFIX_EXPR
            | K::PAREN_EXPR
            | K::FUNCTION_CALL
            | K::ARG_LIST
            | K::DIVERT_TARGET_EXPR
            | K::LIST_EXPR
            | K::INTEGER_LIT
            | K::FLOAT_LIT
            | K::BOOLEAN_LIT => Role::Is(Scope::Code),
            K::MIXED_CONTENT | K::TEXT | K::ESCAPE | K::GLUE_NODE => Role::Inline,
            _ => Role::Transparent,
        }
    }

    fn root(&self) -> Scope {
        // An ink file's top level is root content: a blank line there is
        // where the next line of prose goes.
        Scope::Prose
    }

    fn is_comment(&self, kind: brink_syntax::SyntaxKind) -> bool {
        use brink_syntax::SyntaxKind as K;
        matches!(kind, K::LINE_COMMENT | K::BLOCK_COMMENT)
    }

    fn is_line_comment(&self, kind: brink_syntax::SyntaxKind) -> bool {
        kind == brink_syntax::SyntaxKind::LINE_COMMENT
    }

    fn closes(&self, kind: brink_syntax::SyntaxKind) -> bool {
        use brink_syntax::SyntaxKind as K;
        matches!(
            kind,
            K::NEWLINE | K::R_BRACE | K::R_PAREN | K::R_BRACKET | K::QUOTE
        )
    }

    fn is_bracket_part(&self, kind: brink_syntax::SyntaxKind) -> bool {
        kind == brink_syntax::SyntaxKind::CHOICE_BRACKET_CONTENT
    }

    fn is_choice(&self, kind: brink_syntax::SyntaxKind) -> bool {
        kind == brink_syntax::SyntaxKind::CHOICE
    }
}

struct Native;

impl Surface for Native {
    type L = brink_syntax_native::NativeLanguage;

    fn node(&self, node: &SyntaxNode<Self::L>) -> Role {
        use brink_syntax_native::SyntaxKind as K;
        match node.kind() {
            K::STRING_LIT => Role::Is(Scope::String),
            K::DOC_COMMENT => Role::Is(Scope::Comment),
            K::CHOICE
            | K::CHOICE_START_CONTENT
            | K::CHOICE_BRACKET_CONTENT
            | K::CHOICE_INNER_CONTENT => Role::Is(Scope::Choice),
            // A block is prose in a flow, a scene or a choice, and code in
            // a function or a lambda.
            K::BLOCK => {
                let in_code = node
                    .parent()
                    .is_some_and(|p| matches!(p.kind(), K::FN_DECL | K::LAMBDA_EXPR));
                Role::Is(if in_code { Scope::Code } else { Scope::Prose })
            }
            // `flow main` parses as a line of top-level prose until its
            // `(` or `{` arrives, so a top-level line that starts with a
            // declaration keyword is the declaration being typed.
            K::CONTENT_LINE
                if node.parent().is_some_and(|p| p.kind() == K::SOURCE_FILE)
                    && node
                        .first_token()
                        .and_then(|t| {
                            if t.kind() == K::WHITESPACE {
                                t.next_token()
                            } else {
                                Some(t)
                            }
                        })
                        .is_some_and(|t| {
                            matches!(
                                t.kind(),
                                K::KW_PUB
                                    | K::KW_FLOW
                                    | K::KW_FN
                                    | K::KW_VAR
                                    | K::KW_CONST
                                    | K::KW_LET
                                    | K::KW_FLAGS
                                    | K::KW_STRUCT
                                    | K::KW_EXTERN
                                    | K::KW_IMPORT
                                    | K::KW_USE
                                    | K::KW_MODULE
                            )
                        }) =>
            {
                Role::Is(Scope::Code)
            }
            K::CONTENT_LINE
            | K::PROSE_LINE
            | K::TAG_LINE
            | K::TAG
            | K::SCENE_STITCH
            | K::SCENE_HEADING
            | K::SCENE_TITLE
            | K::SCENE_SLUG
            | K::SCENE_BODY
            | K::CUE
            | K::CUE_NAME
            | K::COMPACT_CUE
            | K::PARENTHETICAL
            | K::CHOICE_BODY
            | K::CHOICE_POINT
            | K::CONDITIONAL_BLOCK
            | K::IF_ARM
            | K::MATCH_ARM
            | K::ALTERNATION_BLOCK
            | K::ENTRY
            | K::ELSE_BRANCH => Role::Is(Scope::Prose),
            K::TEXT | K::ESCAPE | K::GLUE_NODE => Role::Inline,
            K::INTERPOLATION
            | K::LOGIC_LINE
            | K::FLOW_DECL
            | K::FN_DECL
            | K::PARAM_LIST
            | K::PARAM
            | K::VAR_DECL
            | K::CONST_DECL
            | K::FLAGS_DECL
            | K::STRUCT_DECL
            | K::EXTERN_DECL
            | K::USE_DECL
            | K::IMPORT_DECL
            | K::MODULE_DECL
            | K::BANG_DISPATCH
            | K::SPAN
            | K::SPLICE
            | K::LABEL
            | K::CHOICE_GUARD
            | K::MATCH_PATTERN
            | K::ALTERNATION_MARKER
            | K::ANNOTATION_LINE
            | K::DIVERT_STMT
            | K::TUNNEL_CALL
            | K::DIVERT_TARGET
            | K::RETURN_STMT
            | K::PATH
            | K::PATH_EXPR
            | K::PAREN_EXPR
            | K::PREFIX_EXPR
            | K::INFIX_EXPR
            | K::CALL_EXPR
            | K::ARG_LIST
            | K::LAMBDA_EXPR
            | K::ARRAY_LITERAL
            | K::CONSTRUCT_LITERAL
            | K::INTEGER_LIT
            | K::FLOAT_LIT
            | K::BOOLEAN_LIT
            | K::STMT_BLOCK
            | K::LET_STMT
            | K::ASSIGN_STMT
            | K::EXPR_STMT
            | K::IF_STMT
            | K::WHILE_STMT
            | K::FOR_STMT
            | K::UNTIL_STMT
            | K::TYPE_ANNOTATION => Role::Is(Scope::Code),
            _ => Role::Transparent,
        }
    }

    fn root(&self) -> Scope {
        // A `.brink` file's top level is declarations.
        Scope::Code
    }

    fn is_comment(&self, kind: brink_syntax_native::SyntaxKind) -> bool {
        use brink_syntax_native::SyntaxKind as K;
        matches!(
            kind,
            K::LINE_COMMENT | K::BLOCK_COMMENT | K::DOC_COMMENT_OUTER | K::DOC_COMMENT_INNER
        )
    }

    fn is_line_comment(&self, kind: brink_syntax_native::SyntaxKind) -> bool {
        use brink_syntax_native::SyntaxKind as K;
        matches!(
            kind,
            K::LINE_COMMENT | K::DOC_COMMENT_OUTER | K::DOC_COMMENT_INNER
        )
    }

    fn closes(&self, kind: brink_syntax_native::SyntaxKind) -> bool {
        use brink_syntax_native::SyntaxKind as K;
        matches!(
            kind,
            K::NEWLINE | K::R_BRACE | K::R_PAREN | K::R_BRACKET | K::QUOTE
        )
    }

    fn is_bracket_part(&self, kind: brink_syntax_native::SyntaxKind) -> bool {
        kind == brink_syntax_native::SyntaxKind::CHOICE_BRACKET_CONTENT
    }

    fn is_choice(&self, kind: brink_syntax_native::SyntaxKind) -> bool {
        kind == brink_syntax_native::SyntaxKind::CHOICE
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The scope at the `|` in `marked`.
    fn ink(marked: &str) -> Scope {
        let offset = marked.find('|').expect("a caret");
        let source = marked.replacen('|', "", 1);
        scope_at(&source, offset, false)
    }

    fn native(marked: &str) -> Scope {
        let offset = marked.find('|').expect("a caret");
        let source = marked.replacen('|', "", 1);
        scope_at(&source, offset, true)
    }

    #[test]
    fn ink_prose_is_prose_wherever_a_line_of_it_goes() {
        assert_eq!(ink("|"), Scope::Prose);
        assert_eq!(ink("Hello |\n"), Scope::Prose);
        assert_eq!(ink("Hello |"), Scope::Prose);
        assert_eq!(ink("She said |there\n"), Scope::Prose);
        // A new line, after a logic line and inside a knot.
        assert_eq!(ink("~ x = 1\n|"), Scope::Prose);
        assert_eq!(ink("=== knot ===\nHello\n|\n-> END\n"), Scope::Prose);
        // Quotes in prose are prose, not a string.
        assert_eq!(ink("\"Hi|\" she said\n"), Scope::Prose);
        assert_eq!(ink("- Gathered |\n"), Scope::Prose);
        assert_eq!(ink("Text #tag |\n"), Scope::Prose);
    }

    #[test]
    fn ink_logic_and_strings_are_code_and_string() {
        assert_eq!(ink("~ x = |\n"), Scope::Code);
        assert_eq!(ink("~ x = |"), Scope::Code);
        assert_eq!(ink("~ x = \"a|\"\n"), Scope::String);
        // Still being typed: no closing quote yet.
        assert_eq!(ink("~ x = \"a|\n"), Scope::String);
        // After the closing quote is outside it.
        assert_eq!(ink("~ x = \"a\"|\n"), Scope::Code);
        assert_eq!(ink("VAR v = |\n"), Scope::Code);
        assert_eq!(ink("~ f(|)\n"), Scope::Code);
        assert_eq!(ink("-> knot|\n"), Scope::Code);
    }

    #[test]
    fn ink_inline_logic_is_code_and_prose_resumes_after_it() {
        assert_eq!(ink("Hello {|}\n"), Scope::Code);
        assert_eq!(ink("Hello {x|} there\n"), Scope::Code);
        assert_eq!(ink("Hello {x}| there\n"), Scope::Prose);
        assert_eq!(ink("Hello {x} |\n"), Scope::Prose);
        assert_eq!(ink("Hello {\"s|\"}\n"), Scope::String);
        // A conditional's branches are prose again.
        assert_eq!(ink("{x: Yes || No}\n"), Scope::Prose);
        assert_eq!(ink("{ x:\n  - \"In|\" branch\n}\n"), Scope::Prose);
        // ...and its condition is code.
        assert_eq!(ink("{x == y|: Yes}\n"), Scope::Code);
        assert_eq!(ink("{x: Ye|s}\n"), Scope::Prose);
    }

    #[test]
    fn ink_choice_text_closes_brackets_until_it_has_one() {
        assert_eq!(ink("* Hello|\n"), Scope::Choice);
        assert_eq!(ink("* |\n"), Scope::Choice);
        assert_eq!(ink("* Hello |world\n"), Scope::Choice);
        // Already bracketed: a second `[` is just a character.
        assert_eq!(ink("* Hello[.] wor|ld\n"), Scope::Prose);
        assert_eq!(ink("* Hel|lo[.] world\n"), Scope::Prose);
        // A label and a condition are code.
        assert_eq!(ink("* (lab|) Hello\n"), Scope::Code);
        assert_eq!(ink("* {c|} Hello\n"), Scope::Code);
        // The choice's nested content is prose.
        assert_eq!(ink("* Hello\n  Then |\n"), Scope::Prose);
    }

    #[test]
    fn ink_comments() {
        assert_eq!(ink("// note|"), Scope::Comment);
        assert_eq!(ink("// no|te\n"), Scope::Comment);
        assert_eq!(ink("Text // no|te\n"), Scope::Comment);
        assert_eq!(ink("/* a */|\n"), Scope::Prose);
        assert_eq!(ink("/* a| */\n"), Scope::Comment);
    }

    #[test]
    fn ink_reads_only_the_caret_s_knot_and_agrees_with_the_whole_file() {
        let source = "=== a ===\n~ x = \"s\"\nHello\n=== b ===\n* Pick\n~ y = 1\n";
        for offset in 0..=source.len() {
            let whole = classify(&brink_syntax::parse(source).syntax(), offset, &Ink);
            assert_eq!(scope_at(source, offset, false), whole, "at {offset}");
        }
    }

    #[test]
    fn native_flows_are_prose_and_functions_code() {
        assert_eq!(native("flow main() {\n    Hello |\n}\n"), Scope::Prose);
        assert_eq!(native("flow main() {\n    |\n}\n"), Scope::Prose);
        assert_eq!(
            native("flow main() {\n    \"Hi|\" she said\n}\n"),
            Scope::Prose
        );
        assert_eq!(native("flow main() {\n    Hello {x|}\n}\n"), Scope::Code);
        assert_eq!(native("flow main() {\n    ~ let y = |\n}\n"), Scope::Code);
        assert_eq!(
            native("flow main() {\n    ~ let y = \"a|\"\n}\n"),
            Scope::String
        );
        assert_eq!(native("fn f() {\n    |\n}\n"), Scope::Code);
        assert_eq!(native("flow main|"), Scope::Code);
        assert_eq!(native("|"), Scope::Code);
        assert_eq!(native("// no|te\n"), Scope::Comment);
    }

    #[test]
    fn native_choice_text_closes_brackets_until_it_has_one() {
        assert_eq!(
            native("flow main() {\n    {?\n        * Hello|\n    }\n}\n"),
            Scope::Choice
        );
        assert_eq!(
            native("flow main() {\n    {?\n        * Hello[.] wor|ld\n    }\n}\n"),
            Scope::Prose
        );
    }

    #[test]
    fn offsets_past_the_end_or_inside_a_character_are_safe() {
        assert_eq!(ink_at("Hello", 99), Scope::Prose);
        assert_eq!(ink_at("é", 1), Scope::Prose);
    }

    fn ink_at(source: &str, offset: usize) -> Scope {
        scope_at(source, offset, false)
    }
}
