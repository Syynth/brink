//! Issue #3821: a choice that isn't offered keeps its tags to itself. They
//! used to go to the next choice.

// Integration-test convention across this directory: helpers outside
// `#[test]` fns are not covered by clippy.toml's test carve-out.
#![allow(clippy::expect_used)]

use std::sync::Arc;

use brink_format::StoryData;
use brink_runtime::{DotNetRng, Step, Story};

/// The text and tags of the choices at each stop, taking the first one.
fn choices(data: &StoryData) -> Vec<Vec<(String, Vec<String>)>> {
    let (program, line_tables) = brink_runtime::link(data).expect("link");
    let mut story: Story<DotNetRng> = Story::new(Arc::new(program), line_tables);
    let mut stops = Vec::new();
    for _ in 0..100 {
        match story.continue_single().expect("runtime") {
            Step::Line(_) => {}
            Step::Choices(choices) => {
                stops.push(choices.into_iter().map(|c| (c.text, c.tags)).collect());
                story.choose(0).expect("choose");
            }
            Step::Done | Step::End | Step::Suspended => break,
        }
    }
    stops
}

fn choice(text: &str, tags: &[&str]) -> (String, Vec<String>) {
    let tags = tags.iter().map(|t| (*t).to_owned()).collect();
    (text.to_owned(), tags)
}

fn compile_ink(source: &str) -> StoryData {
    let output = brink_compiler::compile("story.ink", |_| Ok(source.to_owned()));
    assert!(output.is_ok(), "{:?}\n{source}", output.as_ref().err());
    output.expect("just asserted above").data
}

#[test]
fn a_choice_with_a_false_condition() {
    let data = compile_ink(
        "VAR open = false\n* {open} The door # locked\n* The window\n* The roof # high\n- -> END\n",
    );
    assert_eq!(
        choices(&data),
        [[choice("The window", &[]), choice("The roof", &["high"])]]
    );
}

#[test]
fn a_choice_that_is_used_up() {
    let data = compile_ink(
        "VAR k = 0\n-> hall\n=== hall\n~ k = k + 1\n{k > 2: -> END}\n\
         * The door # locked\n+ The window\n- -> hall\n",
    );
    assert_eq!(
        choices(&data),
        [
            vec![choice("The door", &["locked"]), choice("The window", &[])],
            vec![choice("The window", &[])],
        ]
    );
}

#[test]
fn a_choice_in_brink() {
    let dir = std::env::temp_dir().join(format!("brink-issue-3821-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("temp dir");
    let entry = dir.join("main.brink");
    let source = "var open = false\nflow main() {\n{?\n\
                  * {if open} The {if open: big} old {if open: oak} door #locked\n\
                  * The window\n}\n-> END\n}\n";
    std::fs::write(&entry, source).expect("write");
    let output = brink_compiler::compile_path(&entry);
    std::fs::remove_dir_all(&dir).ok();
    assert!(output.is_ok(), "{:?}", output.as_ref().err());
    let data = output.expect("just asserted above").data;
    assert_eq!(choices(&data), [[choice("The window", &[])]]);
}
