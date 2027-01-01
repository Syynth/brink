//! Indents a `.brink` file by its brackets. Nothing but the space at the start
//! of lines changes.
//!
//! A line goes one level deeper than the line that opened the innermost bracket
//! around it. So two brackets opened on one line (`{? {`, or a lambda inside a
//! call) indent once. A line that starts with closing brackets goes back to the
//! level of the line that opened the last of them.
//!
//! An entry of an alternation (`- First line.`) counts as a bracket too: the
//! lines after its first go one level deeper than its dash.

use std::ops::Range;

use brink_ir::hir::spacing::is_blank;
use brink_ir::source_tools::FormatError;
use brink_syntax_native::SyntaxKind::{
    self, ENTRY, L_BRACE, L_BRACKET, L_PAREN, NEWLINE, R_BRACE, R_BRACKET, R_PAREN, WHITESPACE,
};
use brink_syntax_native::{ParseSeverity, SyntaxNode, SyntaxToken};
use rowan::{NodeOrToken, TextRange};

pub(crate) fn format(source: &str, indent: &str) -> Result<String, FormatError> {
    let parse = brink_syntax_native::parse(source);
    if parse
        .errors()
        .iter()
        .any(|error| error.severity == ParseSeverity::Error)
    {
        return Err(FormatError::SyntaxErrors);
    }
    let root = parse.syntax();
    let mut brackets = brackets(&root).into_iter().peekable();
    let fixed = fixed_text(&root);

    let mut out = String::with_capacity(source.len());
    // The level of the line that opened each bracket that is still open.
    let mut open: Vec<usize> = Vec::new();
    let mut start = 0;
    for line in source.split_inclusive('\n') {
        let end = start + line.len();
        let text = line.trim_start_matches([' ', '\t']);

        let mut level = open.last().map_or(0, |opener| opener + 1);
        // Where the closing brackets that the line starts with end.
        let mut next = end - text.len();
        let mut leading = true;
        while let Some(Bracket { at, opens }) = brackets.next_if(|bracket| bracket.at.end <= end) {
            if opens {
                open.push(level);
                leading = false;
                continue;
            }
            let opener = open.pop().unwrap_or(0);
            leading = leading && source[next..at.start].trim().is_empty();
            if leading {
                level = opener;
                next = at.end;
            }
        }

        if fixed.iter().any(|range| range.contains(&start)) {
            out.push_str(line);
        } else {
            if !is_blank(text) {
                out.push_str(&indent.repeat(level));
            }
            out.push_str(text);
        }
        start = end;
    }
    Ok(out)
}

struct Bracket {
    at: Range<usize>,
    opens: bool,
}

/// Every bracket that has a partner, in order. Partners are children of the
/// same node, so a lone `(` in a line of prose isn't one.
fn brackets(root: &SyntaxNode) -> Vec<Bracket> {
    let mut found = Vec::new();
    for node in root.descendants() {
        let mut open: Vec<(SyntaxKind, TextRange)> = Vec::new();
        for token in tokens(&node) {
            let partner = match token.kind() {
                kind @ (L_PAREN | L_BRACKET | L_BRACE) => {
                    open.push((kind, token.text_range()));
                    continue;
                }
                R_PAREN => L_PAREN,
                R_BRACKET => L_BRACKET,
                R_BRACE => L_BRACE,
                _ => continue,
            };
            if let Some(i) = open.iter().rposition(|(kind, _)| *kind == partner) {
                found.push(Bracket {
                    at: open[i].1.into(),
                    opens: true,
                });
                found.push(Bracket {
                    at: token.text_range().into(),
                    opens: false,
                });
                open.truncate(i);
            }
        }
        if node.kind() == ENTRY {
            found.extend(entry(&node));
        }
    }
    found.sort_by_key(|bracket| (bracket.at.start, bracket.at.end, bracket.opens));
    found
}

/// An entry as a pair of brackets: its dash opens, and the end of its last word
/// closes.
fn entry(node: &SyntaxNode) -> Vec<Bracket> {
    let dash = tokens(node).next();
    let last = node
        .descendants_with_tokens()
        .filter_map(NodeOrToken::into_token)
        .filter(|token| !matches!(token.kind(), WHITESPACE | NEWLINE))
        .last();
    let (Some(dash), Some(last)) = (dash, last) else {
        return Vec::new();
    };
    let end = usize::from(last.text_range().end());
    vec![
        Bracket {
            at: dash.text_range().into(),
            opens: true,
        },
        Bracket {
            at: end..end,
            opens: false,
        },
    ]
}

fn tokens(node: &SyntaxNode) -> impl Iterator<Item = SyntaxToken> + use<> {
    node.children_with_tokens()
        .filter_map(NodeOrToken::into_token)
}

/// Where a line can start without its leading space being indentation: inside
/// a comment of several lines. A string always ends on its own line.
fn fixed_text(root: &SyntaxNode) -> Vec<Range<usize>> {
    root.descendants_with_tokens()
        .filter_map(NodeOrToken::into_token)
        .filter(|token| !matches!(token.kind(), WHITESPACE | NEWLINE))
        .filter(|token| token.text().contains('\n'))
        // The first character isn't inside: a line may start with the comment.
        .map(|token| usize::from(token.text_range().start()) + 1..token.text_range().end().into())
        .collect()
}

#[cfg(test)]
mod tests;
