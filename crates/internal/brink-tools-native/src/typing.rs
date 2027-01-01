//! What is being typed in a `.brink` file.

use brink_ir::source_tools::Typing;
use brink_syntax_native::{SyntaxKind, SyntaxNode};
use rowan::{GreenNode, TextSize};

pub(crate) fn typing(source: &str, tree: &GreenNode, at: TextSize) -> Typing {
    if is_cue_name(&source[..usize::from(at)]) {
        Typing::CueName
    } else if is_code(tree, at) {
        Typing::Code
    } else {
        Typing::Other
    }
}

/// Whether `before` ends in the first word of a cue, with nothing before its `@` on
/// the line. An `@[` starts an annotation.
///
/// A cue can have more words. But an editor replaces the word that is being typed, so
/// completing the second one of `@MARKET VEN` would give `@MARKET MARKET VENDOR`.
fn is_cue_name(before: &str) -> bool {
    let line = before.rsplit('\n').next().unwrap_or(before).trim_start();
    line.strip_prefix('@').is_some_and(|name| {
        !name.starts_with('[') && !name.contains(|c: char| c.is_whitespace() || "#:".contains(c))
    })
}

/// Whether `at` is between the braces of a `fn` or a `~{ }`.
fn is_code(tree: &GreenNode, at: TextSize) -> bool {
    let root = SyntaxNode::new_root(tree.clone());
    if at > root.text_range().end() {
        return false;
    }
    root.token_at_offset(at)
        .left_biased()
        .into_iter()
        .flat_map(|token| token.parent_ancestors())
        .any(|node| {
            let range = node.text_range();
            node.kind() == SyntaxKind::STMT_BLOCK && range.start() < at && at < range.end()
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at_end(source: &str) -> Typing {
        let tree = brink_syntax_native::parse(source).green().clone();
        typing(source, &tree, TextSize::of(source))
    }

    #[test]
    fn the_first_word_after_an_at_sign_is_a_cue_name() {
        for source in ["@", "@KI", "  @KI", "Hello.\n@KI"] {
            assert_eq!(at_end(source), Typing::CueName, "{source:?}");
        }
    }

    #[test]
    fn nothing_after_that_word_is_a_cue_name() {
        for source in [
            "@MARKET ",
            "@MARKET VEN",
            "@KIT: He",
            "@KIT #ta",
            "@[was",
            "a @KI",
            "@KIT\n",
        ] {
            assert_eq!(at_end(source), Typing::Other, "{source:?}");
        }
    }

    #[test]
    fn code_is_between_the_braces() {
        let source = "fn f() { let a = 1; }\nflow main() {\n  Hi\n  ~{ f(); }\n}\n";
        let tree = brink_syntax_native::parse(source).green().clone();
        let typing = |before: &str| {
            let at = source.find(before).expect("is in the source") + before.len();
            typing(source, &tree, TextSize::try_from(at).expect("is short"))
        };
        assert_eq!(typing("fn f()"), Typing::Other);
        assert_eq!(typing("fn f() {"), Typing::Code);
        assert_eq!(typing("let a = 1;"), Typing::Code);
        assert_eq!(typing("  Hi"), Typing::Other);
        assert_eq!(typing("~{ f();"), Typing::Code);
    }
}
