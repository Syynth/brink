//! Spaces and line breaks at the edges of a line: rules that hold for a line's
//! HIR however it was written, so both frontends use them.

pub use brink_format::{is_blank, is_spacing};

use crate::{Content, ContentPart, Layout, Stmt, Tag};

/// Whether nothing after these parts starts on a new line. A space after the
/// glue doesn't change that.
#[must_use]
pub fn content_ends_with_glue(parts: &[ContentPart]) -> bool {
    match parts {
        [.., ContentPart::Glue] | [.., ContentPart::Glue, ContentPart::Spring] => true,
        [.., ContentPart::Glue, ContentPart::Text(text)] => is_blank(text),
        _ => false,
    }
}

/// Take off the spaces and tabs at the end of a line whose last statement is
/// `last`. ink does this when it compiles the line, so they are gone even
/// where the line break is too: `one ` and then `<>two` is `onetwo` (#3839).
/// Tags come after the text, so the space before one stays.
pub fn trim_line_end(last: &mut Stmt) {
    let Stmt::Content(content) = last else { return };
    if !content.tags.is_empty() {
        return;
    }
    while let Some(ContentPart::Text(text)) = content.parts.last_mut() {
        text.truncate(text.trim_end_matches([' ', '\t']).len());
        if !text.is_empty() {
            break;
        }
        content.parts.pop();
    }
}

/// Between text and a divert right after it, ink has a space: `a-> k` shows
/// `a K.` (#3812). It's a spring of its own, so the text's entry for
/// translators stays as written. Tags would come between the two.
#[must_use]
pub fn spring_before_divert(parts: &[ContentPart], tags: &[Tag]) -> Option<Stmt> {
    let ends_in_text = matches!(
        parts.last(),
        Some(ContentPart::Text(text)) if !text.ends_with(is_spacing)
    );
    (ends_in_text && tags.is_empty()).then(spring)
}

/// ink counts a space between `<>` and a tag: `x<> # t` and then `a` show
/// `x a` (#3793). The same goes for a value, as in `{v} # t` and then `<>a`.
/// A space after text is in the text.
///
/// `tags` is the node of the tag or tags after `parts`, in either language.
/// Where the text has a space already, only ink's layout has another.
pub fn keep_space_before_tags<L: rowan::Language>(
    parts: &mut Vec<ContentPart>,
    tags: Option<&rowan::SyntaxNode<L>>,
    layout: Layout,
) {
    let has_space = match parts.as_slice() {
        [.., ContentPart::Text(text), ContentPart::Glue] => text.ends_with(is_spacing),
        [.., ContentPart::Spring, ContentPart::Glue] => true,
        [
            ..,
            ContentPart::Glue
            | ContentPart::Interpolation(_)
            | ContentPart::InlineConditional(_)
            | ContentPart::InlineSequence(_)
            | ContentPart::Span(_),
        ] => false,
        _ => return,
    };
    if (!has_space || layout.is_ink()) && is_space_before_tags(tags) {
        parts.push(ContentPart::Spring);
    }
}

/// Whether there is a space, and maybe a comment, before the `#` of the first
/// tag in `tags`. It can be inside that node or in front of it.
#[must_use]
pub fn is_space_before_tags<L: rowan::Language>(tags: Option<&rowan::SyntaxNode<L>>) -> bool {
    let hash = tags
        .into_iter()
        .flat_map(rowan::SyntaxNode::descendants_with_tokens)
        .filter_map(rowan::NodeOrToken::into_token)
        .find(|token| token.text() == "#");
    let is_space = |token: &rowan::SyntaxToken<L>| is_blank(token.text());
    std::iter::successors(hash, rowan::SyntaxToken::prev_token)
        .skip(1)
        .take_while(|token| is_space(token) || token.text().starts_with("/*"))
        .any(|token| is_space(&token))
}

/// Take the space that [`keep_space_before_tags`] put at the end of a line, and
/// the tags with it. That keeps the space out of the line's entry for
/// translators. Glue stays next to its space.
#[must_use]
pub fn take_space_before_tags(line: &mut Content) -> Option<Stmt> {
    match line.parts.as_slice() {
        [.., before, ContentPart::Spring] if !matches!(before, ContentPart::Glue) => {
            line.parts.pop();
            Some(Stmt::Content(Content {
                ptr: None,
                parts: vec![ContentPart::Spring],
                tags: std::mem::take(&mut line.tags),
            }))
        }
        _ => None,
    }
}

/// A space that shows only between two pieces of text, as its own statement.
#[must_use]
pub fn spring() -> Stmt {
    Stmt::Content(Content {
        ptr: None,
        parts: vec![ContentPart::Spring],
        tags: Vec::new(),
    })
}
