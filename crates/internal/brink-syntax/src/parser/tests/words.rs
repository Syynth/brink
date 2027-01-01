//! Words that are a keyword in one place and a name everywhere else (#3911).

use super::check;
use crate::{SyntaxKind, parse};

/// The keywords in `src`'s tree, in order, without the ones that are never a
/// name (`VAR`, `true`, …).
fn contextual_keywords(src: &str) -> Vec<String> {
    check(src);
    parse(src)
        .syntax()
        .descendants_with_tokens()
        .filter_map(rowan::NodeOrToken::into_token)
        .filter(|token| super::super::is_contextual(token.kind()))
        .map(|token| token.text().to_owned())
        .collect()
}

const WORDS: [&str; 16] = [
    "and", "or", "mod", "has", "hasnt", "once", "cycle", "shuffle", "stopping", "DONE", "END",
    "ref", "TODO", "INCLUDE", "EXTERNAL", "IMPORT",
];

const NONE: [&str; 0] = [];

#[test]
fn every_word_is_contextual() {
    for word in WORDS {
        let kinds: Vec<SyntaxKind> = crate::lexer::lex(word).iter().map(|t| t.0).collect();
        assert!(super::super::is_contextual(kinds[0]), "{word}: {kinds:?}");
    }
}

#[test]
fn a_word_can_be_a_name() {
    for word in WORDS {
        for src in [
            "VAR @ = 1\n",
            "CONST @ = 1\n",
            "LIST @ = a, b\n",
            "LIST l = @, (b)\n",
            "~ temp @ = 1\n",
            "~ @ = @ + 1\n",
            "~ @ += 1\n",
            "~ @++\n",
            "~ @(1)\n",
            "~ x = (@, l.@)\n",
            "{@}\n",
            "{@ + @}\n",
            "{x - @}\n",
            "{@ > 1: a|b}\n",
            "{@|b}\n",
            "{@ there|b}\n",
            "{\n- @: a\n- else: b\n}\n",
            "{\"{@}\"}\n",
            "* (@) a\n",
            "- (@) a\n",
            "* {@} a\n",
            "== @(x)\nHi.\n= @\nHi.\n",
            "== function f(ref @)\n~ return @\n",
            "-> k(@)\n",
            "-> k.@\n",
            "text with @ in it\n",
        ] {
            let src = src.replace('@', word);
            let expected: &[&str] = if src.contains("(ref ") { &["ref"] } else { &[] };
            assert_eq!(contextual_keywords(&src), expected, "{src}");
        }
    }
}

#[test]
fn operators_come_after_a_value() {
    assert_eq!(contextual_keywords("{and and or}\n"), ["and"]);
    assert_eq!(contextual_keywords("{mod mod mod}\n"), ["mod"]);
    assert_eq!(contextual_keywords("{has has hasnt}\n"), ["has"]);
    assert_eq!(contextual_keywords("{not or or x}\n"), ["or"]);
    assert_eq!(contextual_keywords("{a and \"b\" == c}\n"), ["and"]);
}

#[test]
fn a_kind_of_sequence_needs_a_colon() {
    assert_eq!(contextual_keywords("{once: a|b}\n"), ["once"]);
    assert_eq!(
        contextual_keywords("{shuffle once : a|b}\n"),
        ["shuffle", "once"]
    );
    assert_eq!(contextual_keywords("{stopping:\n- a\n}\n"), ["stopping"]);
    assert_eq!(contextual_keywords("{once two: a|b}\n"), NONE);
    assert_eq!(contextual_keywords("{shuffle once|b}\n"), NONE);
    assert_eq!(contextual_keywords("{cycle == 1: a|b}\n"), NONE);
    assert_eq!(contextual_keywords("{cycle == 1:\n- a\n}\n"), NONE);
}

#[test]
fn done_and_end_are_divert_targets() {
    assert_eq!(contextual_keywords("-> END\n"), ["END"]);
    assert_eq!(contextual_keywords("* a -> DONE\n"), ["DONE"]);
    assert_eq!(contextual_keywords("-> k(-> END)\n"), ["END"]);
}

#[test]
fn ref_comes_before_a_name() {
    assert_eq!(contextual_keywords("~ f(ref x)\n"), ["ref"]);
    assert_eq!(contextual_keywords("~ f(ref x.y, ref)\n"), ["ref"]);
    assert_eq!(contextual_keywords("~ f(ref (x))\n"), ["ref"]);
    assert_eq!(contextual_keywords("~ f(ref 1)\n"), ["ref"]);
    assert_eq!(contextual_keywords("~ f(ref and x)\n"), ["and"]);
    assert_eq!(contextual_keywords("~ f(ref(x), ref - x)\n"), NONE);
}

#[test]
fn a_declaration_starts_a_line() {
    assert_eq!(contextual_keywords("INCLUDE a.ink\n"), ["INCLUDE"]);
    assert_eq!(contextual_keywords("EXTERNAL END(DONE)\n"), ["EXTERNAL"]);
    assert_eq!(contextual_keywords("TODO: and so on\n"), ["TODO"]);
}
