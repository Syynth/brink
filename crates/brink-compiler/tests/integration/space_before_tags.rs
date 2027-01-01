//! The space between a value and a tag shows when the next line is glued on.
//! Text keeps its space anyway. The expected lines are inkjs's
//! (`tools/inkjs-oracle`), for the `.brink` file too.

// Integration-test convention across this directory: helpers outside
// `#[test]` fns are not covered by clippy.toml's test carve-out.
#![allow(clippy::expect_used)]

use std::sync::Arc;

use brink_compiler::CompileOutput;
use brink_runtime::{DotNetRng, Step, Story};

/// Every line, always taking the first choice.
fn lines(output: &CompileOutput) -> Vec<String> {
    let (program, line_tables) = brink_runtime::link(&output.data).expect("link");
    let mut story = Story::<DotNetRng>::new(Arc::new(program), line_tables);
    let mut lines = Vec::new();
    for _ in 0..100 {
        match story.continue_single().expect("runtime") {
            Step::Line(line) => lines.push(line.text),
            Step::Choices(_) => story.choose(0).expect("choose"),
            Step::Done | Step::End | Step::Suspended => break,
        }
    }
    lines
}

#[test]
fn in_ink() {
    let source = "VAR n = 1\n-> s\n=== s ===\n\
        {n} #t\n<>a\n\
        {n}#t\n<>b\n\
        {n:x|y} #t\n<>c\n\
        {n:x|y}#t\n<>d\n\
        z{&x|y} #t # u\n<>e\n\
        { n:\n  {n} #t\n  <>f\n}\n\
        - {n} #t\n  <>g\n\
        - w {n}  #t -> q ->\n  <>i\n\
        -> END\n=== q ===\n<>q\n->->\n";
    let output = brink_compiler::compile("story.ink", |_| Ok(source.to_owned()));
    assert_eq!(
        lines(&output.expect("compiles")),
        [
            "1 a\n", "1b\n", "x c\n", "xd\n", "zx e\n", "1 f\n", "1 g\n", "w 1 qi\n"
        ]
    );
}

/// A `.brink` file is read from disk.
#[test]
fn in_brink() {
    let source = "var n = 1\nflow main() {\n\
        {n} #t\n<>a\n\
        {n}#t\n<>b\n\
        z{&x|y} #t #u\n<>e\n\
        -> END\n}\n";
    let dir = std::env::temp_dir().join(format!("brink-tag-space-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("create a directory");
    let entry = dir.join("main.brink");
    std::fs::write(&entry, source).expect("write the story");
    let output = brink_compiler::compile_path(&entry);
    std::fs::remove_dir_all(&dir).expect("clean up");
    assert_eq!(
        lines(&output.expect("compiles")),
        ["1 a\n", "1b\n", "zx e\n"]
    );
}
