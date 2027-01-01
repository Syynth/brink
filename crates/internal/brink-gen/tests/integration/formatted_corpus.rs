//! Formatting the ink stories in `tests/` changes nothing but how they look
//! (#3908): each one still compiles to the same story, and formatting it again
//! changes nothing. The generated stories of `equivalence.rs` are built without
//! the spaces and strings that the formatter used to get wrong.

// Integration-test convention across the workspace: helpers outside
// `#[test]` fns are not covered by clippy.toml's test carve-out.
#![allow(clippy::unwrap_used)]

use std::path::{Path, PathBuf};

use brink_format::StoryData;
use brink_test_harness::corpus;

const INDENT: &str = "    ";

/// Every `.ink` file below `dir`, as paths from `dir`.
fn ink_files(dir: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    let mut folders = vec![PathBuf::new()];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(dir.join(&folder)).unwrap() {
            let entry = entry.unwrap();
            let path = folder.join(entry.file_name());
            if entry.file_type().unwrap().is_dir() {
                folders.push(path);
            } else if path.extension().is_some_and(|ext| ext == "ink") {
                files.push(path);
            }
        }
    }
    files.sort();
    files
}

/// `story` without the places in the source that its lines are from.
fn without_places((mut story, _): (StoryData, Vec<u8>)) -> StoryData {
    for table in &mut story.line_tables {
        for line in &mut table.lines {
            line.source_location = None;
        }
    }
    story
}

/// What is wrong with the formatted version of the story in `case`, if
/// anything. `Ok(false)` means that the story doesn't compile to begin with.
///
/// Both versions are compiled in `scratch`, because the ids in an included file
/// depend on its path.
fn check(case: &Path, scratch: &Path) -> Result<bool, String> {
    let files = ink_files(case);
    for file in &files {
        let to = scratch.join(file);
        std::fs::create_dir_all(to.parent().unwrap()).unwrap();
        std::fs::copy(case.join(file), to).unwrap();
    }
    if case.join("brink.toml").exists() {
        std::fs::copy(case.join("brink.toml"), scratch.join("brink.toml")).unwrap();
    }
    let entry = scratch.join("story.ink");
    let before = corpus::compile_entry_to_inkb(&entry);

    for file in &files {
        let source = std::fs::read_to_string(case.join(file)).unwrap();
        let once = brink_tools_ink::format(&source, INDENT);
        if brink_tools_ink::format(&once, INDENT) != once {
            let file = case.join(file);
            return Err(format!("formatting {} again changes it", file.display()));
        }
        std::fs::write(scratch.join(file), once).unwrap();
    }
    let Ok(before) = before else {
        return Ok(false);
    };
    let after = corpus::compile_entry_to_inkb(&entry)
        .map_err(|e| format!("{} doesn't compile formatted: {e}", case.display()))?;
    if without_places(before) != without_places(after) {
        return Err(format!("{} is another story formatted", case.display()));
    }
    Ok(true)
}

#[test]
fn a_formatted_story_is_the_same_story() {
    let tests = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../tests");
    let mut cases = corpus::collect_test_cases(&tests.join("tier1"));
    for tier in ["tier1-brink", "tier2", "tier3"] {
        cases.extend(corpus::collect_test_cases(&tests.join(tier)));
    }
    cases.extend(corpus::collect_generated_cases(&tests));

    let scratch = std::env::temp_dir().join(format!("brink-formatted-{}", std::process::id()));
    let mut compiled = 0;
    let mut wrong = Vec::new();
    for (n, case) in cases.iter().enumerate() {
        match check(case, &scratch.join(n.to_string())) {
            Ok(has_story) => compiled += usize::from(has_story),
            Err(why) => wrong.push(why),
        }
    }
    std::fs::remove_dir_all(&scratch).ok();

    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    assert!(
        compiled > 400,
        "only {compiled} of {} compiled",
        cases.len()
    );
}
