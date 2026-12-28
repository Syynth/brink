//! A `"` in text is an ordinary character; only in an expression does it open
//! a string (#3783). The lexer can't tell, so the parser corrects it.

use crate::SyntaxKind::*;
use crate::{SyntaxKind, SyntaxNode, parse};

/// The kinds of the tokens after the last `"` of `src`.
fn after_last_quote(src: &str) -> Vec<SyntaxKind> {
    super::check_lossless(src);
    let mut kinds: Vec<_> = tokens(&parse(src).syntax()).map(|(kind, _)| kind).collect();
    let last = kinds.iter().rposition(|&kind| kind == QUOTE);
    kinds.split_off(last.map_or(0, |last| last + 1))
}

fn tokens(root: &SyntaxNode) -> impl Iterator<Item = (SyntaxKind, String)> + use<> {
    root.descendants_with_tokens()
        .filter_map(rowan::NodeOrToken::into_token)
        .map(|token| (token.kind(), token.text().to_owned()))
}

#[test]
fn an_open_quote_does_not_hide_the_rest_of_the_line() {
    let rest = [
        ("a -> k", vec![IDENT, WHITESPACE, DIVERT, WHITESPACE, IDENT]),
        ("a #t", vec![IDENT, WHITESPACE, HASH, IDENT]),
        ("a // c", vec![IDENT, WHITESPACE, LINE_COMMENT]),
        (r"\#", vec![BACKSLASH, HASH]),
        ("<>", vec![GLUE]),
    ];
    for (text, kinds) in rest {
        for line in ["", "b ", "* ", "- ", "* [x] ", "+ [", "{x:", "{x|", "# "] {
            // Glue, escapes and diverts mean other things in a tag.
            if line == "# " && !matches!(kinds.last(), Some(LINE_COMMENT)) {
                continue;
            }
            assert_eq!(
                after_last_quote(&format!("{line}\"{text}")),
                kinds,
                "{line}\"{text}"
            );
        }
        for block in ["{x:\n", "{x:\n- ", "{stopping:\n- ", "{\n- x: "] {
            assert_eq!(
                after_last_quote(&format!("{block}\"{text}")),
                kinds,
                "{block}\"{text}"
            );
        }
    }
}

#[test]
fn a_quote_in_an_expression_still_opens_a_string() {
    for src in [
        "~ x = \"a -> b # c // d <> [e]\"\n",
        "VAR x = \"a -> b # c // d <> [e]\"\n",
        "\"text {f(\"a -> b # c // d <> [e]\")} text\"\n",
        "\"text -> k(\"a -> b # c // d <> [e]\")\n",
        "{x == \"a -> b # c // d <> [e]\": \"text\"}\n",
    ] {
        super::check(src);
        let found = tokens(&parse(src).syntax())
            .filter(|(kind, text)| *kind == STRING_TEXT && text == "a -> b # c // d <> [e]")
            .count();
        assert_eq!(found, 1, "{src}");
    }
}

/// In `{…}` a `"` can start a string, unless it comes after a value.
#[test]
fn a_quote_after_a_word_does_not_hide_a_separator() {
    let has_sequence = |src: &str| {
        super::check(src);
        let root = parse(src).syntax();
        root.descendants()
            .any(|node| node.kind() == IMPLICIT_SEQUENCE)
    };
    for src in [
        "{She said \"hi|bye\"}\n",
        "{She said, \"hi|bye}\n",
        "{\"Hi\" \"you|there\"}\n",
        "\"{Go \"x -> k|b}\" #t\n",
    ] {
        assert!(has_sequence(src), "{src}");
    }
    for src in ["{\"a|b\"}\n", "{x == \"a|b\"}\n", "{f(x, \"a|b\")}\n"] {
        assert!(!has_sequence(src), "{src}");
    }
}

/// A line is lexed again at most a few times, however many quotes it has.
#[test]
fn many_quotes_parse_quickly() {
    let start = std::time::Instant::now();
    for line in ["\"Hi {x}\" ", "\"Hi ", "{f(\"a\")} \"b\" ", "\"a {true:"] {
        super::check_lossless(&line.repeat(200_000 / line.len()));
    }
    assert!(start.elapsed().as_secs() < 30, "{:?}", start.elapsed());
}
