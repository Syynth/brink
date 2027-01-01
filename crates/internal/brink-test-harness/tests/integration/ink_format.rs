//! Formatting an `.ink` story never changes how it plays.

#![allow(clippy::unwrap_used)]

use std::path::Path;

use brink_test_harness::ExploreConfig;
use brink_test_harness::corpus::{collect_test_cases, explore_from_ink};

/// Copies `from` to `to` with its `.ink` files formatted. The files that
/// formatting again would change are added to `unsettled`.
fn copy_formatted(from: &Path, to: &Path, unsettled: &mut Vec<String>) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let path = entry.unwrap().path();
        let copy = to.join(path.file_name().unwrap());
        if path.is_dir() {
            copy_formatted(&path, &copy, unsettled);
        } else if path.extension().is_some_and(|ext| ext == "ink") {
            let source = std::fs::read_to_string(&path).unwrap();
            let shown = path.to_string_lossy();
            let tidy = brink_ide::format(&shown, &source, None).unwrap();
            let again = brink_ide::format(&shown, &tidy, None).unwrap();
            if again != tidy {
                unsettled.push(shown.into_owned());
            }
            std::fs::write(copy, tidy).unwrap();
        } else if path.file_name().is_some_and(|name| name == "brink.toml") {
            std::fs::copy(&path, copy).unwrap();
        }
    }
}

#[test]
fn a_formatted_story_plays_the_same() {
    let tests = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../tests");
    let cases = collect_test_cases(&tests);
    let config = ExploreConfig {
        max_depth: 20,
        max_episodes: 100,
    };
    let scratch = std::env::temp_dir().join(format!("brink-ink-format-{}", std::process::id()));

    let mut played = 0;
    let mut changed = Vec::new();
    let mut unsettled = Vec::new();
    for (i, case) in cases.iter().enumerate() {
        // A story that doesn't compile has nothing to compare.
        let Ok(before) = explore_from_ink(&case.join("story.ink"), &config) else {
            continue;
        };
        let copy = scratch.join(i.to_string());
        copy_formatted(case, &copy, &mut unsettled);
        if explore_from_ink(&copy.join("story.ink"), &config).as_ref() != Ok(&before) {
            changed.push(case.strip_prefix(&tests).unwrap().display().to_string());
        }
        played += 1;
    }
    std::fs::remove_dir_all(scratch).unwrap();
    assert!(played > 400, "only {played} stories played");
    assert!(
        changed.is_empty() && unsettled.is_empty(),
        "formatting changes how these play: {changed:#?}\nformatting twice changes these: {unsettled:#?}"
    );
}
