//! Issue #1564: the warnings on an `INCLUDE` that doesn't do what it looks
//! like, as in ink. How included files play is pinned against ink's own
//! answers in `tests/tier4-generated/include*`.

// Integration-test convention across this directory: helpers outside
// `#[test]` fns are not covered by clippy.toml's test carve-out.
#![allow(clippy::expect_used)]

/// The codes and marked source of the warnings for a story with these files
/// next to it: some text, a knot only, a variable only, and a file that only
/// includes the text.
fn warnings(story: &str) -> Vec<(String, String)> {
    let read = |path: &str| {
        let text = match path {
            "story.ink" => story,
            "text.ink" => "Text.\n",
            "knot.ink" => "// A comment.\n\n=== a_knot ===\n-> END\n",
            "value.ink" => "VAR value = 1\n",
            "nested.ink" => "INCLUDE text.ink\n",
            "nested_knot.ink" => "INCLUDE knot.ink\n",
            _ => return Err(std::io::ErrorKind::NotFound.into()),
        };
        Ok(text.to_owned())
    };
    let output = brink_compiler::compile("story.ink", read);
    assert!(output.is_ok(), "{:?}\n{story}", output.as_ref().err());
    let warnings = output.expect("just asserted above").warnings;
    warnings
        .iter()
        .map(|w| {
            let marked = story.get(std::ops::Range::<usize>::from(w.range));
            let marked = marked.unwrap_or("not in story.ink").trim();
            (w.code.as_str().to_owned(), marked.to_owned())
        })
        .collect()
}

fn warning(code: &str, marked: &str) -> Vec<(String, String)> {
    vec![(code.to_owned(), marked.to_owned())]
}

#[test]
fn text_included_in_a_knot_never_plays() {
    let in_knot = |file: &str| format!("-> k\n=== k ===\nHi.\nINCLUDE {file}\n-> END\n");
    for file in ["text.ink", "nested.ink"] {
        let expected = warning("E198", &format!("INCLUDE {file}"));
        assert_eq!(warnings(&in_knot(file)), expected);
    }
    for file in ["knot.ink", "value.ink", "nested_knot.ink"] {
        assert_eq!(warnings(&in_knot(file)), []);
    }
    let in_block = "{true:\n  Hi.\n  INCLUDE text.ink\n}\n-> END\n";
    assert_eq!(warnings(in_block), warning("E198", "INCLUDE text.ink"));
}

#[test]
fn an_include_under_a_choice_is_warned_about() {
    let under = |file: &str| format!("+ one\n  INCLUDE {file}\n+ two\n- end\n-> END\n");
    for file in ["text.ink", "nested.ink", "value.ink"] {
        let expected = warning("E199", &format!("INCLUDE {file}"));
        assert_eq!(warnings(&under(file)), expected);
    }
    assert_eq!(warnings(&under("knot.ink")), []);

    let deeper = "+ one\n+ + deeper\nINCLUDE text.ink\n- end\n-> END\n";
    assert_eq!(warnings(deeper), warning("E199", "INCLUDE text.ink"));
    let below_a_gather = "+ one\n+ two\n-\nINCLUDE text.ink\n-> END\n";
    assert_eq!(warnings(below_a_gather), []);
}
