//! Where flows and functions are in `.brink`, and how to indent them elsewhere.

use brink_ir::source_tools::{Inside, Level, Region, dedent, line_start};
use brink_syntax_native::{SyntaxKind, SyntaxNode};
use rowan::{GreenNode, NodeOrToken, TextRange, TextSize};

pub(crate) fn region(source: &str, tree: &GreenNode, declaration: TextRange) -> Option<Region> {
    let root = SyntaxNode::new_root(tree.clone());
    let node = root
        .covering_element(declaration)
        .ancestors()
        .find(|node| matches!(node.kind(), SyntaxKind::FLOW_DECL | SyntaxKind::FN_DECL))?;
    // One in a `module` block isn't beside the ones in the rest of the file.
    let parent = node.parent()?;
    let is_top = parent.kind() == SyntaxKind::SOURCE_FILE;
    if !is_top && parent.parent()?.kind() != SyntaxKind::FLOW_DECL {
        return None;
    }

    // Without its closing bracket, where it ends is a guess.
    let body = node.children().last()?;
    if body.last_token()?.kind() != SyntaxKind::R_BRACE {
        return None;
    }

    let start = line_start(source, owned_start(&node));
    let end: usize = node.text_range().end().into();
    let rest = source[end..].split_inclusive('\n').next().unwrap_or("");
    let is_last = rest.trim().is_empty() || rest.trim_start().starts_with("//");
    let end = if is_last { end + rest.len() } else { end };

    let lines = TextRange::new(start, TextSize::try_from(end).ok()?);
    Some(Region {
        lines,
        cut: cut(source, lines),
        inside: is_top.then(|| inside(source, &node)).flatten(),
    })
}

/// `lines` with the empty lines on one side of it, if it has them on both. The
/// start and end of a body count as empty lines.
fn cut(source: &str, lines: TextRange) -> TextRange {
    let (start, end) = (usize::from(lines.start()), usize::from(lines.end()));
    let (before, after) = (&source[..start], &source[end..]);
    let has_own_lines =
        (before.is_empty() || before.ends_with('\n')) && source[..end].ends_with('\n');
    if !has_own_lines {
        return lines;
    }
    let is_empty = |line: &&str| line.trim().is_empty();
    let above: usize = before
        .split_inclusive('\n')
        .rev()
        .take_while(is_empty)
        .map(str::len)
        .sum();
    let below: usize = after
        .split_inclusive('\n')
        .take_while(is_empty)
        .map(str::len)
        .sum();
    let is_first = before[..start - above].trim_end().ends_with('{') || above == start;
    let is_last = after[below..].trim_start().starts_with('}') || below == after.len();
    let (above, below) = if above > 0 && (below > 0 || is_last) {
        (above, 0)
    } else if is_first {
        (0, below)
    } else {
        (0, 0)
    };
    let size = |offset| TextSize::try_from(offset).unwrap_or_default();
    TextRange::new(size(start - above), size(end + below))
}

/// Where the docs and annotations of `decl` start.
fn owned_start(decl: &SyntaxNode) -> TextSize {
    let mut start = decl.text_range().start();
    // Line breaks since the last thing that isn't one. Docs have to be right above,
    // but an annotation belongs to what follows it, however far.
    let mut line_breaks = 0;
    let mut before = decl.prev_sibling_or_token();
    while let Some(element) = before {
        match element.kind() {
            SyntaxKind::NEWLINE => line_breaks += 1,
            SyntaxKind::ANNOTATION_LINE => {
                start = element.text_range().start();
                // Its line break is in it.
                line_breaks = 0;
            }
            SyntaxKind::DOC_COMMENT | SyntaxKind::DOC_COMMENT_OUTER if line_breaks <= 1 => {
                start = element.text_range().start();
                line_breaks = 0;
            }
            SyntaxKind::LINE_COMMENT | SyntaxKind::BLOCK_COMMENT if line_breaks <= 1 => {
                line_breaks = 0;
            }
            kind if kind.is_trivia() => {}
            _ => break,
        }
        before = element.prev_sibling_or_token();
    }
    start
}

/// The end of the body, if it is one that can have flows in it.
fn inside(source: &str, decl: &SyntaxNode) -> Option<Inside> {
    if decl.kind() != SyntaxKind::FLOW_DECL {
        return None;
    }
    let body = decl.children().find(|it| it.kind() == SyntaxKind::BLOCK)?;
    let close = body
        .last_child_or_token()
        .filter(|it| it.kind() == SyntaxKind::R_BRACE)?;
    let is_empty = body.children_with_tokens().all(|it| match it {
        NodeOrToken::Node(_) => false,
        NodeOrToken::Token(token) => {
            token.kind().is_trivia()
                || matches!(
                    token.kind(),
                    SyntaxKind::NEWLINE | SyntaxKind::L_BRACE | SyntaxKind::R_BRACE
                )
        }
    });
    Some(Inside {
        at: line_start(source, close.text_range().start()),
        is_empty,
    })
}

pub(crate) fn relevel(text: &str, to: Level, indent: &str) -> String {
    let indent = match to {
        Level::Top => "",
        Level::Nested => indent,
    };
    let mut result = String::from("\n");
    for line in dedent(text).split_inclusive('\n') {
        if !line.trim().is_empty() {
            result.push_str(indent);
        }
        result.push_str(line);
    }
    result
}
