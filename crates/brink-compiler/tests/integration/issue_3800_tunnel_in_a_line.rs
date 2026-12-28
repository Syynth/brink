//! A line that calls a tunnel or starts a thread: its line break (#3800) and
//! the order of its text (#3802). The expected lines for `.ink` are inkjs's
//! (`tools/inkjs-oracle`).

// Integration-test convention across this directory: helpers outside
// `#[test]` fns are not covered by clippy.toml's test carve-out.
#![allow(clippy::expect_used)]

use std::sync::Arc;

use brink_runtime::{DotNetRng, Step, Story};

/// Play a compiled story: each line, with its tags after a ` #`.
fn lines(data: &brink_format::StoryData) -> Vec<String> {
    let (program, line_tables) = brink_runtime::link(data).expect("link");
    let mut story = Story::<DotNetRng>::new(Arc::new(program), line_tables);
    let mut lines = Vec::new();
    for _ in 0..100 {
        match story.continue_single().expect("runtime") {
            Step::Line(line) => lines.push(
                std::iter::once(line.text.trim_end_matches('\n'))
                    .chain(line.tags.iter().map(String::as_str))
                    .collect::<Vec<_>>()
                    .join(" #"),
            ),
            Step::Choices(_) => {
                lines.push("[choices]".to_owned());
                return lines;
            }
            Step::Done | Step::End | Step::Suspended => return lines,
        }
    }
    lines
}

/// Play `body`, then a line `w`. Every tunnel prints `b`: `in` returns on that
/// line, `out` on the next, `two` has a line before it. `none` prints nothing.
fn play(body: &str) -> Vec<String> {
    let source = format!(
        "-> s\n=== s ===\n{body}\nw\n-> END\n\
         === in ===\nb ->->\n=== out ===\nb\n->->\n=== none ===\n->->\n\
         === two ===\na line\nb ->->\n=== glue ===\nb <>\n->->\n\
         === thread ===\nb -> DONE\n"
    );
    let output = brink_compiler::compile("story.ink", |_| Ok(source.clone()));
    assert!(output.is_ok(), "{:?}\n{source}", output.as_ref().err());
    lines(&output.expect("just asserted above").data)
}

/// The same for a `.brink` file, which is read from disk.
fn play_brink(line: &str) -> Vec<String> {
    let source = format!(
        "flow main() {{\n  {line}\n  w\n  -> END\n}}\n\
         flow q() {{\n  b\n  return\n}}\nflow none() {{\n  return\n}}\n"
    );
    let dir = std::env::temp_dir().join(format!("brink-issue-3800-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("temp dir");
    let entry = dir.join("main.brink");
    std::fs::write(&entry, &source).expect("write");
    let output = brink_compiler::compile_path(&entry);
    std::fs::remove_dir_all(&dir).ok();
    assert!(output.is_ok(), "{:?}\n{source}", output.as_ref().err());
    lines(&output.expect("just asserted above").data)
}

/// Issue #3800: the line ends after the call.
#[test]
fn a_line_ends_after_the_tunnel_it_calls() {
    for line in ["a @", "- a @", "{true:\n  a @\n}", "{\n- true: a @\n}"] {
        for (call, shown) in [
            ("-> in ->", &["a b", "w"][..]),
            ("-> out ->", &["a b", "w"]),
            ("-> none ->", &["a", "w"]),
            ("-> two ->", &["a a line", "b", "w"]),
            ("-> glue ->", &["a b w"]),
            ("<- thread", &["a b", "w"]),
            ("-> none -> in ->", &["a b", "w"]),
        ] {
            assert_eq!(play(&line.replace('@', call)), shown, "{line}: {call}");
        }
    }
    assert_eq!(play("{1} -> in ->"), ["1 b", "w"]);
    assert_eq!(play("a # t -> in ->"), ["a b #t", "w"]);
    assert_eq!(play("a -> in ->\n<> c"), ["a b c", "w"]);
    assert_eq!(play("a -> in ->\n* x\n- "), ["a b", "[choices]"]);
}

/// A line in the middle of a block's arm ends too.
#[test]
fn a_line_of_a_block_ends_after_the_tunnel_it_calls() {
    for block in [
        "{true:\n  @\n  y\n}",
        "{false:\n  z\n- else:\n  @\n  y\n}",
        "{\n- true: @\n  y\n}",
        "{stopping:\n- @\n  y\n- z\n}",
    ] {
        for line in ["a -> in ->", "a <- thread", "a -> none -> in ->"] {
            assert_eq!(
                play(&block.replace('@', line)),
                ["a b", "y", "w"],
                "{block}: {line}"
            );
        }
        assert_eq!(
            play(&block.replace('@', "{1} -> in ->")),
            ["1 b", "y", "w"],
            "{block}"
        );
        assert_eq!(
            play(&block.replace('@', "a # t -> in ->")),
            ["a b #t", "y", "w"],
            "{block}"
        );
    }
}

/// ink adds no break to a line with only a call, or with only tags before it.
#[test]
fn a_line_with_only_a_call_has_no_break_of_its_own() {
    assert_eq!(play("-> in ->"), ["b w"]);
    assert_eq!(play("<- thread"), ["b w"]);
    assert_eq!(play("- -> in ->"), ["b w"]);
    assert_eq!(play("# t -> in ->"), ["b w #t"]);
    assert_eq!(play("{true:\n  -> in ->\n  y\n}"), ["b y", "w"]);
    assert_eq!(play("{\n- true: -> in ->\n  y\n}"), ["b y", "w"]);
}

/// The line of a multi-line `{…}` ends after the `}`, whatever its arms hold.
#[test]
fn a_block_ends_its_line_after_a_call() {
    for block in [
        "{true:\n  -> in ->\n}",
        "{\n- true: -> in ->\n}",
        "{\n- true:\n  -> in ->\n}",
        "{\n- true: <- thread\n}",
        "{stopping:\n- -> in ->\n- z\n}",
    ] {
        assert_eq!(play(block), ["b", "w"], "{block}");
    }
    assert_eq!(play("{\n- true: a\n  -> in ->\n}"), ["a", "b", "w"]);
    assert_eq!(play("{\n- true: a # t -> in ->\n}"), ["a b #t", "w"]);
    assert_eq!(play("{\n- true: # t -> in ->\n}"), ["b #t", "w"]);
}

/// Issue #3802: what follows an inline `{…}` comes after the tunnel its branch
/// calls, and so do the line's tags.
#[test]
fn text_after_a_branch_comes_after_its_tunnel() {
    assert_eq!(play("{true: a -> in ->} e"), ["a b e", "w"]);
    assert_eq!(play("{true: a -> out ->} e"), ["a b", "e", "w"]);
    assert_eq!(play("{true: a -> two ->} e"), ["a a line", "b e", "w"]);
    assert_eq!(play("{true: a -> none ->} e"), ["a e", "w"]);
    assert_eq!(play("{true: a <- thread} e"), ["a b e", "w"]);
    assert_eq!(play("x {true: -> in ->} e"), ["x b e", "w"]);
    assert_eq!(play("x {true: a -> in ->} e {true: c}"), ["x a b e c", "w"]);
    assert_eq!(play("{true: a -> in ->}{true: c} e"), ["a b c e", "w"]);
    assert_eq!(play("{true: {true: a -> in ->} c} e"), ["a b c e", "w"]);
    assert_eq!(play("{&a -> in ->|z} e"), ["a b e", "w"]);
    assert_eq!(play("{!a -> in ->} e"), ["a b e", "w"]);
    assert_eq!(play("{true: a -> in ->} <> e"), ["a b e", "w"]);
    assert_eq!(play("{true:\n  {true: a -> in ->} e\n}"), ["a b e", "w"]);

    assert_eq!(play("{true: a -> out ->} e # t"), ["a b", "e #t", "w"]);
    assert_eq!(
        play("{true: a # u -> out ->} e # t"),
        ["a b #u", "e #t", "w"]
    );
    assert_eq!(play("{true: a -> in ->} # t"), ["a b #t", "w"]);
}

#[test]
fn the_same_in_a_brink_file() {
    assert_eq!(play_brink("a -> none ->"), ["a", "w"]);
    assert_eq!(play_brink("-> none ->"), ["w"]);
    assert_eq!(play_brink("a -> q ->"), ["a b", "w"]);
    assert_eq!(play_brink("x {if true: a -> q ->} e"), ["x a b", "e", "w"]);
    assert_eq!(play_brink("x {if true: a -> none ->} e"), ["x a e", "w"]);
}
