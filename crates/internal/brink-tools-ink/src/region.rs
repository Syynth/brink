//! Where knots and stitches are in `.ink`, and how to turn one into the other.

use brink_ir::doc_extended_start;
use brink_ir::source_tools::{Inside, Level, Region, line_start};
use brink_syntax::{SyntaxKind, SyntaxNode, SyntaxToken};
use rowan::{GreenNode, TextRange, TextSize};

/// A knot or stitch goes on until the next header, or the docs of that.
pub(crate) fn region(source: &str, tree: &GreenNode, declaration: TextRange) -> Option<Region> {
    let root = SyntaxNode::new_root(tree.clone());
    let node = root
        .covering_element(declaration)
        .ancestors()
        .find(|node| matches!(node.kind(), SyntaxKind::KNOT_DEF | SyntaxKind::STITCH_DEF))?;
    // A stitch before the first knot can't trade places with a knot, which would
    // take it in.
    if node.kind() == SyntaxKind::STITCH_DEF
        && !node.ancestors().any(|it| it.kind() == SyntaxKind::KNOT_DEF)
    {
        return None;
    }
    let range = node.text_range();
    // The blanks before a header are in the node above it.
    let header = |at| {
        // The dash in `- == foo` belongs to what is above it, and docs above
        // the dash do too.
        let before = root.token_at_offset(at).left_biased();
        let after_dash = std::iter::successors(before, SyntaxToken::prev_token)
            .find(|it| !it.kind().is_trivia())
            .is_some_and(|it| it.kind() != SyntaxKind::NEWLINE);
        if after_dash {
            return Some(at);
        }
        size(doc_extended_start(source, line_start(source, at).into()))
    };
    let start = header(range.start())?;
    let end = if usize::from(range.end()) < source.len() {
        header(range.end())?
    } else {
        range.end()
    };
    let inside = (node.kind() == SyntaxKind::KNOT_DEF).then_some(Inside {
        at: end,
        is_empty: false,
    });
    let lines = TextRange::new(start, end.max(start));
    Some(Region {
        lines,
        cut: lines,
        inside,
    })
}

fn size(offset: usize) -> Option<TextSize> {
    TextSize::try_from(offset).ok()
}

pub(crate) fn relevel(text: &str, from: Level, to: Level) -> String {
    if from == to {
        return text.to_owned();
    }
    let mut result = String::with_capacity(text.len() + 6);
    let mut has_header = false;
    for line in text.split_inclusive('\n') {
        // The docs are above the header.
        if has_header || !line.trim_start().starts_with('=') {
            result.push_str(line);
            continue;
        }
        has_header = true;
        let header = line.trim().trim_matches('=').trim();
        match to {
            Level::Top => {
                result.push_str("=== ");
                result.push_str(header);
                result.push_str(" ===");
            }
            Level::Nested => {
                result.push_str("= ");
                result.push_str(header);
            }
        }
        if line.ends_with('\n') {
            result.push('\n');
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The dash in `- == foo` belongs to what is above it.
    #[test]
    fn a_region_starts_after_the_dash() {
        let source = "== a\n/// Doc.\n- = b\nx\n= c\n- (l) == d\ny\n";
        let tree = brink_syntax::parse(source).green().clone();
        let lines = |name: &str| {
            let at = TextSize::try_from(source.find(name)?).ok()?;
            let region = region(source, &tree, TextRange::at(at, TextSize::from(1)))?;
            Some(&source[region.lines])
        };
        assert_eq!(lines("a\n"), source.strip_suffix("== d\ny\n"));
        assert_eq!(lines("b\n"), Some("= b\nx\n"));
        assert_eq!(lines("c\n"), Some("= c\n- (l) "));
        assert_eq!(lines("d\n"), Some("== d\ny\n"));
    }

    #[test]
    fn a_header_keeps_its_params_and_docs() {
        for (stitch, knot) in [
            ("= foo\nHello.\n", "=== foo ===\nHello.\n"),
            ("= foo(a, b)\nHello.\n", "=== foo(a, b) ===\nHello.\n"),
            ("/// Doc.\n= foo\n= 1", "/// Doc.\n=== foo ===\n= 1"),
            ("= foo", "=== foo ==="),
        ] {
            assert_eq!(relevel(stitch, Level::Nested, Level::Top), knot);
            assert_eq!(relevel(knot, Level::Top, Level::Nested), stitch);
        }
        assert_eq!(
            relevel("== foo\nHi.\n", Level::Top, Level::Nested),
            "= foo\nHi.\n"
        );
    }
}
