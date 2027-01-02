//! Issue #3524 in `.brink`: a captured block of several lines that a
//! convention's handler puts inside a line of text gives several lines, not
//! one line with breaks in it. The decision log ("Content-as-value",
//! 2026-08-01) expected this and left it to be proven.

use std::collections::BTreeMap;
use std::sync::Arc;

use brink_compiler::project::Project;
use brink_environment::OptionOverrides;
use brink_runtime::{DotNetRng, Step, Story};
use brink_source_tree::InMemory;

const CONFIG: &str = "[project]\nconventions = \"story.brink\"\n";

const STORY: &str = r#"@[convention(claims = "^(?<name>[A-Z]+)$", order = 10, block)]
fn cue(name: string, body: content) >{
  {name}: {body}!
}

flow main() {
  VENDOR
  You shouldn't be here.
  Not after dark.

  Just an ordinary line.
  -> END
}
"#;

#[test]
fn a_captured_block_is_split_into_its_lines() {
    let files = BTreeMap::from([
        ("brink.toml".to_owned(), CONFIG.to_owned()),
        ("story.brink".to_owned(), STORY.to_owned()),
    ]);
    let environment = Project::load(
        &InMemory::new(files),
        "story.brink",
        &OptionOverrides::default(),
    )
    .expect("loads");
    let output = brink_compiler::project::compile(&environment).expect("compiles");
    let (program, line_tables) = brink_runtime::link(&output.data).expect("links");
    let mut story = Story::<DotNetRng>::new(Arc::new(program), line_tables);
    let mut lines = Vec::new();
    while let Step::Line(line) = story.continue_single().expect("runs") {
        lines.push(line.text);
    }
    assert_eq!(
        lines,
        [
            "VENDOR: You shouldn't be here.\n",
            // The captured block ends its own last line.
            "Not after dark.\n",
            "!\n",
            "Just an ordinary line.\n"
        ]
    );
}
