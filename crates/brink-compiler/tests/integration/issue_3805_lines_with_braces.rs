//! Lines with `{…}` and tags. The expected lines are inkjs's
//! (`tools/inkjs-oracle`), for `.brink` files too: the same line means the same
//! in both languages.

// Integration-test convention across this directory: helpers outside
// `#[test]` fns are not covered by clippy.toml's test carve-out.
#![allow(clippy::expect_used)]

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use brink_runtime::{DotNetRng, Step, Story};

fn with_tags(text: &str, tags: &[String]) -> String {
    std::iter::once(text.trim_end_matches('\n'))
        .chain(tags.iter().map(String::as_str))
        .collect::<Vec<_>>()
        .join(" #")
}

/// Play a compiled story, always taking the first choice: each line with its
/// tags after a ` #`, and each choice as `<text #tag>`.
fn lines(data: &brink_format::StoryData) -> Vec<String> {
    let (program, line_tables) = brink_runtime::link(data).expect("link");
    let mut story = Story::<DotNetRng>::new(Arc::new(program), line_tables);
    let mut lines = Vec::new();
    for _ in 0..100 {
        match story.continue_single().expect("runtime") {
            Step::Line(line) => lines.push(with_tags(&line.text, &line.tags)),
            Step::Choices(choices) => {
                lines.extend(
                    choices
                        .iter()
                        .map(|c| format!("<{}>", with_tags(&c.text, &c.tags))),
                );
                story.choose(0).expect("choose");
            }
            Step::Done | Step::End | Step::Suspended => return lines,
        }
    }
    lines
}

/// Play `line`, then `w`. `k` prints `K.` and ends, `q` prints `b` and returns.
fn compile_ink(line: &str) -> brink_format::StoryData {
    let source = format!(
        "VAR n = 1\n-> s\n=== s ===\n{line}\nw\n-> END\n\
         === q ===\nb\n->->\n=== k ===\nK.\n-> END\n"
    );
    let output = brink_compiler::compile("story.ink", |_| Ok(source.clone()));
    assert!(output.is_ok(), "{:?}\n{source}", output.as_ref().err());
    output.expect("just asserted above").data
}

fn ink(line: &str) -> Vec<String> {
    lines(&compile_ink(line))
}

/// The same for a `.brink` file, which is read from disk.
fn compile_brink(line: &str) -> brink_format::StoryData {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let source = format!(
        "flow main() {{\n  ~ let n = 1\n  {line}\n  w\n  -> END\n}}\n\
         flow q() {{\n  b\n  return\n}}\nflow k() {{\n  K.\n  -> END\n}}\n"
    );
    let dir = std::env::temp_dir().join(format!(
        "brink-issue-3805-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&dir).expect("temp dir");
    let entry = dir.join("main.brink");
    std::fs::write(&entry, &source).expect("write");
    let output = brink_compiler::compile_path(&entry);
    std::fs::remove_dir_all(&dir).ok();
    assert!(output.is_ok(), "{:?}\n{source}", output.as_ref().err());
    output.expect("just asserted above").data
}

fn brink(line: &str) -> Vec<String> {
    lines(&compile_brink(line))
}

/// Issue #3805: a branch that leaves the line leaves the rest of it out.
#[test]
fn a_branch_that_leaves_the_line_ends_it() {
    for (line, shown) in [
        ("x {true: a -> k} y", &["x a K."][..]),
        ("{true: a -> k} y", &["a K."]),
        ("{true: -> k} y", &["K."]),
        ("x {&a -> k|b} y", &["x a K."]),
        ("{true: a -> k} y # t", &["a K."]),
        ("{true: a # u -> k} y # t", &["a K. #u"]),
        ("x {true: a -> q -> k} y", &["x a b", "K."]),
        ("x {true: a} {true: b -> k} y", &["x a b K."]),
        ("x {true: a -> k}{true: b} y", &["x a K."]),
        ("x {true: {true: a -> k}} y", &["x a K."]),
    ] {
        assert_eq!(ink(line), shown, "{line}");
    }
}

/// The branches that stay keep it.
#[test]
fn a_branch_that_stays_on_the_line_keeps_the_rest() {
    for (line, shown) in [
        ("{false: a -> k|c} y # t", &["c y #t", "w"][..]),
        ("{false: a -> k} y", &["y", "w"]),
        ("{true: a -> q ->} y", &["a b", "y", "w"]),
    ] {
        assert_eq!(ink(line), shown, "{line}");
    }
}

/// The same in a `.brink` file.
#[test]
fn a_branch_leaves_the_line_in_a_brink_file() {
    for (line, shown) in [
        ("x {if true: a -> k} y", &["x a K."][..]),
        ("x {& a -> k|b} y", &["x a K."]),
        ("x {if false: a -> k else: c} y", &["x c y", "w"]),
    ] {
        assert_eq!(brink(line), shown, "{line}");
    }
}

/// Issue #3804: a space next to a `{…}` is text.
#[test]
fn a_space_beside_braces_is_kept() {
    for (line, shown) in [
        ("x {n} {if true: a} y", &["x 1 a y", "w"][..]),
        ("x {if true: a} {if true: c} y", &["x a c y", "w"]),
        ("x {& a|b} {& c|d} y", &["x a c y", "w"]),
        ("x \\{ {if true: a} y", &["x { a y", "w"]),
        ("{n} -> q ->", &["1 b", "w"]),
        ("{n} <> y", &["1 y", "w"]),
        ("x {n}{if true: a} y", &["x 1 a y", "w"]),
        ("x {n}{if true:a} y", &["x 1a y", "w"]),
    ] {
        assert_eq!(brink(line), shown, "{line}");
    }
}

/// Issue #3806: a one-line `{…}` is part of its line, at the start of it too.
#[test]
fn a_line_can_start_with_braces() {
    for (line, shown) in [
        ("{if true: a} y", &["a y", "w"][..]),
        ("{if true: a else: b} y", &["a y", "w"]),
        ("{if false: a} y", &["y", "w"]),
        ("{if false: a else: b} -> k", &["b K."]),
        ("{& a|b}", &["a", "w"]),
        ("{& a|b} y", &["a y", "w"]),
        ("{if true: a}{& c|d} y", &["a c y", "w"]),
        ("x {if true: a} -> q ->", &["x a b", "w"]),
        ("{& a|b} # t", &["a #t", "w"]),
    ] {
        assert_eq!(brink(line), shown, "{line}");
    }
}

/// One inside another keeps its place.
#[test]
fn braces_inside_braces_keep_their_place() {
    for (line, shown) in [
        ("p {if true: {if true: a}} y", &["p a y", "w"][..]),
        ("p {if true: {& a|b}} y", &["p a y", "w"]),
        ("p {if true: {if true: a} z} y", &["p a z y", "w"]),
    ] {
        assert_eq!(brink(line), shown, "{line}");
    }
}

/// Over several lines it is still a block.
#[test]
fn braces_over_several_lines_are_a_block() {
    assert_eq!(brink("{if true {\n    a\n    c\n  }}"), ["a", "c", "w"]);
    assert_eq!(brink("{&\n    - a\n    - c\n  }"), ["a", "w"]);
}

/// Issue #3799: a tag ends where it does in ink.
#[test]
fn a_tag_ends_at_a_divert_or_the_end_of_its_branch() {
    for (line, shown) in [
        ("a # t -> k", &["a K. #t"][..]),
        ("a # t # u -> k", &["a K. #t #u"]),
        ("a # t -> q ->", &["a b #t", "w"]),
        ("# t -> k", &["K. #t"]),
        ("x {& a # t|b} y", &["x a y #t", "w"]),
        ("x {if true: a # t else: b} y", &["x a y #t", "w"]),
        ("{if true: a # t -> k} y", &["a K. #t"]),
    ] {
        assert_eq!(brink(line), shown, "{line}");
    }
}

/// `\->` is an arrow in the tag, and so is one in braces.
#[test]
fn a_tag_can_hold_an_arrow() {
    for (line, shown) in [
        ("a # t \\-> k", &["a #t -> k", "w"][..]),
        ("a # t {-> k} v", &["a #t {-> k} v", "w"]),
    ] {
        assert_eq!(brink(line), shown, "{line}");
    }
}

/// Issue #3807: tags on a choice line, in the part they are written in.
#[test]
fn a_choice_line_keeps_its_tags() {
    for (line, shown) in [
        ("* a # t", &["<a #t>", "a #t", "w"][..]),
        ("* [a # t] b", &["<a #t>", "b", "w"]),
        ("* a # t [b] c", &["<a b #t>", "a c #t", "w"]),
        ("* a # t [b # u] c # v", &["<a b #t #u>", "a c #t #v", "w"]),
        ("* a # t -> k", &["<a #t>", "a K. #t"]),
        ("* a [b] c # u -> k", &["<a b>", "a c K. #u"]),
        ("* a # t {\n      z\n    }", &["<a #t>", "a #t", "z", "w"]),
    ] {
        assert_eq!(brink(&format!("{{?\n    {line}\n  }}")), shown, "{line}");
    }
}

/// Issue #3809: `\->` is an arrow in text. It covers one arrow, as in ink.
#[test]
fn text_can_hold_an_arrow() {
    for (line, shown) in [
        ("a \\-> k", &["a -> k", "w"][..]),
        ("a \\-> -> k", &["a -> K."]),
        ("a \\->\\-> k", &["a ->-> k", "w"]),
        ("a \\\\ -> k", &["a \\ K."]),
        ("x {if true: a \\-> k} y", &["x a -> k y", "w"]),
        ("{?\n    * a \\-> k\n  }", &["<a -> k>", "a -> k", "w"]),
    ] {
        assert_eq!(brink(line), shown, "{line}");
    }
}

/// Issue #3810: a space before a divert or a `<>` is text in a branch too.
#[test]
fn a_space_before_a_divert_in_a_branch_is_kept() {
    for (line, shown) in [
        ("p {true: {n} -> k} y", &["p 1 K."][..]),
        ("p {true: {&a|b} -> k} y", &["p a K."]),
        ("p {&{n} -> k|c} y", &["p 1 K."]),
        ("p {true: \\# -> k} y", &["p # K."]),
        ("p {true: \\# <>z} y", &["p # z y", "w"]),
        ("p{true: -> k} y", &["p K."]),
        ("p{true: <>z} y", &["p z y", "w"]),
        ("p{&  -> k|x} y", &["p K."]),
        ("p{true:-> k} y", &["pK."]),
        ("{true: -> k} y", &["K."]),
        ("{false: a| -> k}", &["K."]),
    ] {
        assert_eq!(ink(line), shown, "{line}");
    }
}

/// A space with no text of its own is a spring, not a line for translators
/// (the #3507 ruling).
#[test]
fn a_space_alone_is_not_a_line() {
    let source = "VAR n = 1\n-> s\n=== s ===\n{n: -> k}\n=== k ===\n\
                  p{n: -> q ->} y {n: {n} -> q ->}\n{n:\n  {n} -> q ->\n}\n-> END\n\
                  === q ===\nb\n->->\n";
    let output = brink_compiler::compile("story.ink", |_| Ok(source.to_string()));
    assert!(output.is_ok(), "{:?}", output.as_ref().err());
    let data = output.expect("just asserted above").data;
    let alone: Vec<_> = data
        .line_tables
        .iter()
        .flat_map(|table| &table.lines)
        .filter(|line| line.flags.contains(brink_format::LineFlags::ALL_WS))
        .collect();
    assert!(alone.is_empty(), "{alone:?}");
    assert_eq!(lines(&data), ["p b", "y 1 b", "1 b"]);
}

/// Issue #3812: text and a divert right after it have a space between them.
#[test]
fn a_divert_right_after_text_has_a_space() {
    for (line, shown) in [
        ("a-> k", &["a K."][..]),
        ("a-> q ->", &["a b", "w"]),
        ("a<- k", &["a K."]),
        ("a \\\\-> k", &["a \\ K."]),
        ("a/* c */-> k", &["a K."]),
        ("a {n}b-> k", &["a 1b K."]),
        ("- a-> k", &["a K."]),
        ("{true:a-> k}", &["a K."]),
        ("{true:a-> q ->} y", &["a b", "y", "w"]),
        ("p {true:a-> k} y", &["p a K."]),
        ("{&a-> k|b}", &["a K."]),
        ("{true:\n  a-> k\n}", &["a K."]),
        ("{\n- true: a-> k\n}", &["a K."]),
        ("{true:\n  a\n  -> k\n}", &["a", "K."]),
    ] {
        assert_eq!(ink(line), shown, "{line}");
    }
}

/// Not after a value or a `<>`, before tags, or on a choice line.
#[test]
fn other_diverts_have_no_added_space() {
    for (line, shown) in [
        ("{n}-> k", &["1K."][..]),
        ("a {n}-> k", &["a 1K."]),
        ("a<>-> k", &["aK."]),
        ("a# t -> k", &["aK. #t"]),
        ("* a-> k", &["<a>", "aK."]),
        ("* a[b]c-> k", &["<ab>", "acK."]),
    ] {
        assert_eq!(ink(line), shown, "{line}");
    }
}

/// The space isn't part of the text, whose translations still fit.
#[test]
fn the_added_space_is_not_in_the_line_table() {
    let source = "VAR n = 1\n-> s\n=== s ===\na, {n}b-> k\n=== k ===\na,-> END\n";
    let output = brink_compiler::compile("story.ink", |_| Ok(source.to_string()));
    assert!(output.is_ok(), "{:?}", output.as_ref().err());
    let data = output.expect("just asserted above").data;
    let table = format!("{:?}", data.line_tables);
    assert!(table.contains("Plain(\"a,\")"), "{table}");
    assert!(table.contains("Literal(\"b\")"), "{table}");
}

/// Issue #3814: in a string, a backslash takes the next character as it is.
#[test]
fn a_backslash_in_a_string() {
    for (line, shown) in [
        (r#"{"say \"hi\""}"#, r#"say "hi""#),
        (r#"{"a\\b"}"#, r"a\b"),
        (r#"{"a\#b"}"#, "a#b"),
        (r#"{"a\nb"}"#, "anb"),
        (r#"{"a\{b\}"}"#, "a{b}"),
        (r#"{"a\"{n}\"b"}"#, r#"a"1"b"#),
        (r#"{"a\nb" == "anb"}"#, "true"),
    ] {
        assert_eq!(ink(line), [shown, "w"], "{line}");
    }
}

/// The entries for translators, as text with `{}` for each value.
fn entries(data: &brink_format::StoryData) -> Vec<String> {
    let text = |content: &brink_format::LineContent| match content {
        brink_format::LineContent::Plain(text) => text.clone(),
        brink_format::LineContent::Template(parts) => parts
            .iter()
            .map(|part| match part {
                brink_format::LinePart::Literal(text) => text.as_str(),
                _ => "{}",
            })
            .collect(),
    };
    data.line_tables
        .iter()
        .flat_map(|table| &table.lines)
        .map(|line| text(&line.content))
        .collect()
}

/// The space at a branch's start is not in the entry, except beside other
/// text.
#[test]
fn a_branch_entry_has_no_leading_space() {
    for (line, has, shown) in [
        ("{n: a}", &["a"][..], &["a", "w"][..]),
        ("{n: a} y", &["a y"], &["a y", "w"]),
        ("{n: a {n}} y", &["a {} y"], &["a 1 y", "w"]),
        ("{& a| b} y", &["a y", "b y"], &["a y", "w"]),
        ("{n: {& a|b}} y", &["a y", "b y"], &["a y", "w"]),
        ("p<>\n{n: a}", &["p", "a"], &["p a", "w"]),
        ("p<>\n{& a|b}", &["p", "a", "b"], &["p a", "w"]),
        ("p{n: a} y", &["p a y"], &["p a y", "w"]),
        ("p{& a|b} y", &["p a y", "pb y"], &["p a y", "w"]),
        ("p{n: <>a} y", &["p a y"], &["p a y", "w"]),
        ("p{n: {n: a}} y", &["p a y"], &["p a y", "w"]),
        ("{n: {!a} }", &["a "], &["a", "w"]),
    ] {
        let data = compile_ink(line);
        let entries = entries(&data);
        for text in has {
            assert!(entries.iter().any(|e| e == text), "{line}: {entries:?}");
        }
        assert_eq!(lines(&data), shown, "{line}");
    }
}

/// Issue #3937: a space is text in a branch that has nothing else, too.
#[test]
fn a_branch_of_only_a_space_shows_it() {
    for (line, shown) in [
        ("p{n: }y", &["p y", "w"][..]),
        ("p{n: |b}y", &["p y", "w"]),
        ("p{n == 2:b| }y", &["p y", "w"]),
        ("p{n == 2:b|}y", &["py", "w"]),
        ("p{& |b}y", &["p y", "w"]),
        ("p{n: }{n: }y", &["p y", "w"]),
        ("p {n: } y", &["p y", "w"]),
        ("p{n: }", &["p", "w"]),
        ("p{n: }\n<>y", &["p y", "w"]),
        ("p{n: }-> k", &["p K."]),
        ("p{n:{n}<> }", &["p1 w"]),
        ("p{n: # t}y", &["p y #t", "w"]),
        ("p{n:# t}y", &["py #t", "w"]),
        ("{n: # t}y", &["y #t", "w"]),
        ("* go{n: }y", &["<go y>", "go y", "w"]),
        ("~ temp t = \"a{n: }b\"\n{t}", &["a b", "w"]),
    ] {
        assert_eq!(ink(line), shown, "{line}");
    }
}

/// Issue #3811: the space at a branch's start shows in `.brink` as in ink.
#[test]
fn a_branch_keeps_its_leading_space() {
    for (line, twin, shown) in [
        ("p{if n == 1: a} y", "p{n: a} y", &["p a y", "w"][..]),
        ("p{if n == 1:a} y", "p{n:a} y", &["pa y", "w"]),
        ("p {if n == 1: a} y", "p {n: a} y", &["p a y", "w"]),
        (
            "p{if n == 2:a else: b} y",
            "p{n == 2:a| b} y",
            &["p b y", "w"],
        ),
        ("p{if n == 2:a else:b} y", "p{n == 2:a|b} y", &["pb y", "w"]),
        ("p{& a|b} y", "p{& a|b} y", &["p a y", "w"]),
        ("p{&a| b}{&a| b}", "p{&a| b}{&a| b}", &["paa", "w"]),
        ("p{if n == 1: {n}} y", "p{n: {n}} y", &["p 1 y", "w"]),
        (
            "p{if n == 1: {& a|b}} y",
            "p{n: {& a|b}} y",
            &["p a y", "w"],
        ),
        ("p{if n == 1: <>a} y", "p{n: <>a} y", &["p a y", "w"]),
        ("p{if n == 1: -> k}", "p{n: -> k}", &["p K."]),
        (
            "p{if n == 1: -> q ->} y",
            "p{n: -> q ->} y",
            &["p b", "y", "w"],
        ),
        ("p{& -> k|b}", "p{& -> k|b}", &["p K."]),
        ("p<>\n  {if n == 1: a}", "p<>\n{n: a}", &["p a", "w"]),
        ("p<>\n  {& a|b}", "p<>\n{& a|b}", &["p a", "w"]),
        ("{if n == 1: a} y", "{n: a} y", &["a y", "w"]),
    ] {
        assert_eq!(ink(twin), shown, "{twin}");
        assert_eq!(brink(line), shown, "{line}");
    }
}

/// Issue #3768: a branch of only a space, in braces that are alone on their
/// line, shows a blank line.
#[test]
fn a_branch_of_only_a_space_is_a_blank_line() {
    for (line, twin, shown) in [
        (
            "a\n{if n == 1: }\nb",
            "a\n{n: }\nb",
            &["a", "", "b", "w"][..],
        ),
        ("a\n{if n == 1:\t}\nb", "a\n{n:\t}\nb", &["a", "", "b", "w"]),
        ("a\n{if n == 1:}\nb", "a\n{n:}\nb", &["a", "b", "w"]),
        ("a\n{if n == 2: }\nb", "a\n{n == 2: }\nb", &["a", "b", "w"]),
        (
            "a\n{if n == 2:x else: }\nb",
            "a\n{n == 2:x| }\nb",
            &["a", "", "b", "w"],
        ),
        (
            "a\n{if n == 2:x else if n == 1: }\nb",
            "a\n{n == 2:x|{n == 1: }}\nb",
            &["a", "", "b", "w"],
        ),
        (
            "a\n{if n == 1: }{if n == 1: }\nb",
            "a\n{n: }{n: }\nb",
            &["a", "", "b", "w"],
        ),
    ] {
        assert_eq!(ink(twin), shown, "{twin}");
        assert_eq!(brink(line), shown, "{line}");
    }
    // A branch over several lines has no such space.
    for line in [
        "a\n{if n == 1: \n}\nb",
        "a\n{if n == 1:\n  }\nb",
        "a\n{if n == 1 { }}\nb",
    ] {
        assert_eq!(brink(line), ["a", "b", "w"], "{line}");
    }
}

/// An `else if` in a line of text stays where it is written.
#[test]
fn an_else_if_keeps_its_place_in_the_line() {
    for (line, twin, shown) in [
        (
            "p{if n == 2:a else if n == 1:b}y",
            "p{n == 2:a|{n == 1:b}}y",
            &["pby", "w"][..],
        ),
        (
            "p{if n == 2:a else if n == 3:b else:c}y",
            "p{n == 2:a|{n == 3:b|c}}y",
            &["pcy", "w"],
        ),
        (
            "p{if n == 2:a else if n == 3:b else if n == 1: c}<> y",
            "p{n == 2:a|{n == 3:b|{n == 1: c}}}<> y",
            &["p c y", "w"],
        ),
        (
            "p{if n == 2:a else if n == 1:-> k}y",
            "p{n == 2:a|{n == 1:-> k}}y",
            &["pK."],
        ),
        (
            "{?\n  * go{if n == 2:a else if n == 1:b}y\n  }",
            "* go{n == 2:a|{n == 1:b}}y",
            &["<goby>", "goby", "w"],
        ),
    ] {
        assert_eq!(ink(twin), shown, "{twin}");
        assert_eq!(brink(line), shown, "{line}");
    }
}

/// Issue #3930: and so does the space at its end. The one before `else` only
/// separates the word.
#[test]
fn a_branch_keeps_its_trailing_space() {
    for (line, twin, shown) in [
        ("p{if n == 1:a }y", "p{n:a }y", &["pa y", "w"][..]),
        ("p{if n == 1:{n} }y", "p{n:{n} }y", &["p1 y", "w"]),
        ("p{if n == 1: {n} } y", "p{n: {n} } y", &["p 1 y", "w"]),
        ("p{if n == 1:a {n} }y", "p{n:a {n} }y", &["pa 1 y", "w"]),
        ("p{if n == 2:a else:b }y", "p{n == 2:a|b }y", &["pb y", "w"]),
        ("p{if n == 1:a else:b}y", "p{n:a|b}y", &["pay", "w"]),
        ("p{if n == 1:{n} else:b}y", "p{n:{n}|b}y", &["p1y", "w"]),
        (
            "p{if n == 2:a else if n == 1:b }y",
            "p{n == 2:a|{n == 1:b }}y",
            &["pb y", "w"],
        ),
        ("p{&{n} |b}y", "p{&{n} |b}y", &["p1 y", "w"]),
        ("p{&a |b}y", "p{&a |b}y", &["pa y", "w"]),
        ("p{if n == 1: }y", "p{n: }y", &["p y", "w"]),
        ("p{& |b}y", "p{& |b}y", &["p y", "w"]),
        ("p{if n == 1: # t}y", "p{n: # t}y", &["p y #t", "w"]),
        ("p{if n == 1:{n} }", "p{n:{n} }", &["p1", "w"]),
        ("p{if n == 1:{n} }\n  <>y", "p{n:{n} }\n<>y", &["p1 y", "w"]),
        ("p{if n == 1:{n}<> }", "p{n:{n}<> }", &["p1 w"]),
        (
            "p{if n == 1:{n} }-> q ->",
            "p{n:{n} }-> q ->",
            &["p1 b", "w"],
        ),
        (
            "{?\n  * go{if n == 1:{n} }y\n  }",
            "* go{n:{n} }y",
            &["<go1 y>", "go1 y", "w"],
        ),
    ] {
        assert_eq!(ink(twin), shown, "{twin}");
        assert_eq!(brink(line), shown, "{line}");
    }
}

/// Over several lines, a branch's indentation isn't text.
#[test]
fn indentation_is_not_a_leading_space() {
    let line = "p<>\n  {if n == 1:\n    a\n  }";
    assert_eq!(brink(line), ["pa", "w"]);
}

/// The space is in an entry only where it shows.
#[test]
fn a_brink_branch_entry_has_no_leading_space() {
    for (line, has) in [
        ("{if n == 1: a}", &["a"][..]),
        ("{if n == 1: a} y", &["a y"]),
        ("{& a|b} y", &["a y", "b y"]),
        ("p{if n == 1: a} y", &["p a y"]),
        ("p{& a| b} y", &["p a y", "p b y"]),
        ("p{if n == 1: -> k}", &["p"]),
    ] {
        let entries = entries(&compile_brink(line));
        for text in has {
            assert!(entries.iter().any(|e| e == text), "{line}: {entries:?}");
        }
    }
}

/// Text and a divert right after it have a space between them in `.brink`
/// too, which isn't in the text's entry.
#[test]
fn a_brink_divert_right_after_text_has_a_space() {
    for (line, twin, shown) in [
        ("a-> k", "a-> k", &["a K."][..]),
        ("a-> q ->", "a-> q ->", &["a b", "w"]),
        ("a {n}b-> k", "a {n}b-> k", &["a 1b K."]),
        ("p{if n == 1:a-> k}", "p{n:a-> k}", &["pa K."]),
        (
            "p{if n == 1:a-> q ->} y",
            "p{n:a-> q ->} y",
            &["pa b", "y", "w"],
        ),
        ("{&a-> k|b}", "{&a-> k|b}", &["a K."]),
        ("{n}-> k", "{n}-> k", &["1K."]),
        ("a<>-> k", "a<>-> k", &["aK."]),
        ("a#t -> k", "a#t -> k", &["aK. #t"]),
        ("{?\n    * a-> k\n  }", "* a-> k", &["<a>", "aK."]),
    ] {
        assert_eq!(ink(twin), shown, "{twin}");
        assert_eq!(brink(line), shown, "{line}");
    }
    let entries = entries(&compile_brink("a,-> k"));
    assert!(entries.iter().any(|e| e == "a,"), "{entries:?}");
}

/// Issue #3839: spaces at the end of a line aren't part of it. They show where
/// the line break goes too, at a `<>` or at the end of a function.
#[test]
fn a_space_at_the_end_of_a_line_is_dropped() {
    for (line, shown) in [
        ("a \n<>b", &["ab", "w"][..]),
        ("a\t \n<>b", &["ab", "w"]),
        ("{n} \n<>b", &["1b", "w"]),
        ("a \n\n<>b", &["ab", "w"]),
        ("a <>\nb", &["a b", "w"]),
        ("a # t \n<>b", &["a b #t", "w"]),
        ("a \n-> q ->", &["a", "b", "w"]),
    ] {
        assert_eq!(ink(line), shown, "{line:?}");
        assert_eq!(brink(line), shown, "{line:?}");
    }
    // Not on a choice line, where ink keeps it.
    let kept = ["<a>", "a b", "w"];
    assert_eq!(ink("* a \n  <>b"), kept);
    assert_eq!(brink("{?\n    * a {\n      <>b\n    }\n  }"), kept);

    let entries = entries(&compile_brink("a, "));
    assert!(entries.iter().any(|e| e == "a,"), "{entries:?}");
}

/// The same for a space with a `\` before it, which `.brink` doesn't have.
#[test]
fn an_escaped_space_at_the_end_of_a_line_is_dropped() {
    for (line, shown) in [
        ("a\\ \n<>b", &["ab", "w"][..]),
        ("a\\ // c\n<>b", &["ab", "w"]),
        ("- a\\ \n<>b", &["ab", "w"]),
        ("{n:\n  a\\ \n  <>b\n}", &["ab", "w"]),
        ("* a\\ \n  <>b", &["<a>", "a b", "w"]),
        ("a\\ b", &["a b", "w"]),
    ] {
        assert_eq!(ink(line), shown, "{line:?}");
    }
}

/// Issue #3923: only a space and a tab are spacing. Any other kind of space is
/// text, such as the wide space that starts a paragraph in Japanese.
#[test]
fn other_kinds_of_spaces_are_text() {
    for space in ["\u{3000}", "\u{a0}", "\u{2003}"] {
        for (line, shown) in [
            ("_a_", &["_a_", "w"][..]),
            (" _a_ ", &["_a_", "w"]),
            ("_", &["_", "w"]),
            ("_{n}_", &["_1_", "w"]),
            ("{\"_a_\"}", &["_a_", "w"]),
            ("a_<>\n_b", &["a__b", "w"]),
            ("a #_t_", &["a #_t_", "w"]),
            ("a_-> k", &["a_ K."]),
        ] {
            let (line, shown) = (
                line.replace('_', space),
                shown
                    .iter()
                    .map(|s| s.replace('_', space))
                    .collect::<Vec<_>>(),
            );
            assert_eq!(ink(&line), shown, "{line:?}");
            assert_eq!(brink(&line), shown, "{line:?}");
        }
        let line = format!("{{true:{space}a{space}}}b");
        assert_eq!(ink(&line), [&format!("{space}a{space}b"), "w"]);
    }
}

/// A translated line can have such spaces where the original has none.
#[test]
fn a_wide_space_in_a_translated_line_is_kept() {
    let mut data = compile_ink("a");
    for entry in data.line_tables.iter_mut().flat_map(|t| &mut t.lines) {
        if let brink_format::LineContent::Plain(text) = &mut entry.content
            && text == "a"
        {
            *text = " \u{3000}a\u{3000} ".to_owned();
        }
    }
    assert_eq!(lines(&data), ["\u{3000}a\u{3000}", "w"]);
}

/// ink takes comments out before it reads a line, so a space after one is a
/// space on that line.
#[test]
fn a_space_after_a_comment_is_text() {
    for (line, shown) in [
        ("{n}/* c */ -> k", &["1 K."][..]),
        ("{n}/* c *//* d */ -> k", &["1 K."]),
        ("{n}/* c */ # t -> k", &["1 K. #t"]),
        ("x{true:/* c */ -> k}", &["x K."]),
        ("x{true:{n}/* c */ }y", &["x1 y", "w"]),
        ("* a/* c */ -> k", &["<a>", "a K."]),
        ("* [a]/* c */ ", &["<a>", "", "w"]),
        ("* [a]/* c */", &["<a>", "w"]),
    ] {
        assert_eq!(ink(line), shown, "{line:?}");
    }
}
