//! A tag can hold `{…}`, and what is in there is checked like anything else.
//! The checks used to leave out tags (#3965).

// Integration-test convention across this directory: helpers outside
// `#[test]` fns are not covered by clippy.toml's test carve-out.
#![allow(clippy::expect_used)]

use std::sync::atomic::{AtomicU32, Ordering};

use brink_compiler::{CompileError, Dialect, OptionOverrides};
use brink_ir::Severity;

/// Each error's and warning's code, and what it points at.
fn errors(dialect: Dialect, source: &str) -> Vec<(String, String)> {
    static NEXT: AtomicU32 = AtomicU32::new(0);

    let options = OptionOverrides {
        dialect: Some(dialect),
        ..OptionOverrides::default()
    };
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("brink-tags-{}-{n}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("create a folder");
    let entry = dir.join("story.ink");
    std::fs::write(&entry, source).expect("write the story");
    let output = brink_compiler::compile_path_with_options(&entry, options);
    std::fs::remove_dir_all(&dir).ok();
    let found = match output {
        Ok(output) => output.warnings,
        Err(CompileError::Diagnostics(found)) => found,
        Err(other) => return vec![(other.to_string(), String::new())],
    };
    let found = found.iter().filter(|d| d.severity != Severity::Info);
    found
        .map(|d| {
            let at = &source[std::ops::Range::from(d.range)];
            (d.code.as_str().to_owned(), at.to_owned())
        })
        .collect()
}

/// The places a `{…}` can be in. The first is the one that always worked.
const PLACES: [&str; 7] = [
    "Hi {HERE}",
    "Hi # a {HERE}",
    "# {HERE}",
    "* a # {HERE}",
    "* [a # {HERE}] b",
    "* a [b] c # {HERE}",
    "Hi # {yes:a {HERE}|b}",
];

#[track_caller]
fn check(dialect: Dialect, before: &str, expression: &str, after: &str, expected: (&str, &str)) {
    for place in PLACES {
        let line = place.replace("HERE", expression);
        let source = format!("VAR yes = true\n{before}{line}\n- -> END\n{after}");
        let (code, at) = expected;
        assert_eq!(
            errors(dialect, &source),
            [(code.to_owned(), at.to_owned())],
            "{source}"
        );
    }
}

#[test]
fn an_error_in_a_tag_is_an_error() {
    let p = "STRUCT P = #{a: int}\nVAR p = P #{a: 1}\n";
    check(Dialect::Brink, p, "p.bogus", "", ("E185", "bogus"));
    let same = "== function same(a: int): int\n~ return a\n";
    check(Dialect::Brink, "", r#"same("x")"#, same, ("E063", "same"));
}

#[test]
fn a_condition_in_a_tag_is_checked() {
    let xs = "VAR xs = #[1]\n";
    check(Dialect::Brink, xs, "first(xs):x", "", ("E116", "first"));
}

#[test]
fn plain_ink_has_no_brink_features_in_a_tag_either() {
    check(Dialect::StrictInk, "", "#[1]", "", ("E051", "#[1]"));
}

#[test]
fn a_temp_cannot_be_read_in_a_tag_above_its_line() {
    let after = "== unused\n-> END\n";
    for place in ["Hi {z}", "Hi # {z}", "# a {yes:{z}}"] {
        let source = format!("VAR yes = true\n{place}\n~ temp z = 1\n{{z}}\n-> END\n{after}");
        let found = errors(Dialect::StrictInk, &source);
        assert_eq!(found, [("E193".to_owned(), "z".to_owned())], "{source}");
    }
}

#[test]
fn a_parameter_that_only_a_tag_uses_has_a_type() {
    for place in PLACES {
        let line = place.replace("HERE", "p * 2");
        for (argument, expected) in [
            ("1", vec![]),
            (r#""a""#, vec![("E063".to_owned(), "k".to_owned())]),
        ] {
            let source = format!("VAR yes = true\n-> k({argument})\n== k(p)\n{line}\n- -> END\n");
            assert_eq!(errors(Dialect::Brink, &source), expected, "{source}");
        }
    }
}

#[test]
fn what_a_call_in_a_tag_does_counts_as_an_effect() {
    for line in ["{h()}", "# {h()}", "Hi # a {h()}"] {
        let source = format!(
            "VAR n = 0\n{{f()}}\n-> END\n\
             == function f()\n@[effects(pure)]\n{line}\n~ return 1\n\
             == function h()\n~ n = 1\n~ return 1\n"
        );
        let found = errors(Dialect::Brink, &source);
        let codes: Vec<&str> = found.iter().map(|(code, _)| code.as_str()).collect();
        assert_eq!(codes, ["E103"], "{source}");
    }
}

#[test]
fn a_callback_in_a_choice_or_a_tag_may_not_change_the_story() {
    let spy = "== function spy(n: int): int\n~ seen = seen + n\n~ return n\n";
    check(
        Dialect::Brink,
        "VAR seen = 0\n",
        "len(map(#[1, 2], #fn(spy)))",
        spy,
        ("E119", "map"),
    );
    for choice in ["* a {HERE}", "* [a {HERE}] b", "* a [b] c {HERE}"] {
        let line = choice.replace("HERE", "len(map(#[1, 2], #fn(spy)))");
        let source = format!("VAR seen = 0\n{line}\n- -> END\n{spy}");
        let found = errors(Dialect::Brink, &source);
        assert_eq!(found, [("E119".to_owned(), "map".to_owned())], "{source}");
    }
}
