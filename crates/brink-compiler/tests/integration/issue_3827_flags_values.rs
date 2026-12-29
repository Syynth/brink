//! Issue #3827: a `flags` item in `.brink` can have a value, as in ink's
//! `LIST`. The expected text is inkjs's (`tools/inkjs-oracle`) for the same
//! items in a `LIST`.

// Integration-test convention across this directory: helpers outside
// `#[test]` fns are not covered by clippy.toml's test carve-out.
#![allow(clippy::expect_used)]

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use brink_format::StoryData;
use brink_runtime::{DotNetRng, Step, Story};

fn play(data: &StoryData) -> String {
    let (program, line_tables) = brink_runtime::link(data).expect("link");
    let mut story: Story<DotNetRng> = Story::new(Arc::new(program), line_tables);
    let mut text = String::new();
    for _ in 0..100 {
        match story.continue_single().expect("runtime") {
            Step::Line(line) => text += &line.text,
            _ => break,
        }
    }
    text
}

const BODY: &str = "{LIST_VALUE(A)} {LIST_VALUE(B)} {LIST_VALUE(C)}: {L}: {LIST_ALL(L)}";

fn play_ink(items: &str) -> String {
    let source = format!("LIST L = {items}\n{BODY}\n-> END\n");
    let output = brink_compiler::compile("story.ink", |_| Ok(source.clone()));
    assert!(output.is_ok(), "{:?}\n{source}", output.as_ref().err());
    play(&output.expect("just asserted above").data)
}

/// The same for a `.brink` file, which is read from disk.
fn play_brink(items: &str) -> String {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let dir = std::env::temp_dir().join(format!(
        "brink-issue-3827-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&dir).expect("temp dir");
    let entry = dir.join("main.brink");
    let source = format!("flags L = {items}\nflow main() {{\n{BODY}\n-> END\n}}\n");
    std::fs::write(&entry, &source).expect("write");
    let output = brink_compiler::compile_path(&entry);
    std::fs::remove_dir_all(&dir).ok();
    assert!(output.is_ok(), "{:?}\n{source}", output.as_ref().err());
    play(&output.expect("just asserted above").data)
}

#[test]
fn flags_items_can_have_a_value() {
    for (items, expected) in [
        ("A, (B), C", "1 2 3: B: A, B, C\n"),
        ("A = 2, (B), C", "2 3 4: B: A, B, C\n"),
        ("(A = 10), B = 20, (C = 30)", "10 20 30: A, C: A, B, C\n"),
        ("(A = 5), (B = -2), C", "5 -2 -1: B, A: B, C, A\n"),
    ] {
        assert_eq!(play_ink(items), expected, "LIST L = {items}");
        assert_eq!(play_brink(items), expected, "flags L = {items}");
    }
}

/// The item after the largest value wraps around, as C#'s does. inkjs has no
/// 32-bit integers, so it's no guide here.
#[test]
fn an_item_after_the_largest_value_wraps_around() {
    let expected = "2147483647 -2147483648 -2147483647: : B, C, A\n";
    assert_eq!(play_ink("A = 2147483647, B, C"), expected);
    assert_eq!(play_brink("A = 2147483647, B, C"), expected);
}
