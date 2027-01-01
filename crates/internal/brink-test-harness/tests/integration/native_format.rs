//! Formatting a `.brink` story never changes how it plays, whatever its
//! indentation was.

#![allow(clippy::unwrap_used)]

use std::path::Path;

use brink_test_harness::corpus::{load_golden_transcript, run_native_transcript};

/// `source` with its indentation replaced by noise.
fn scrambled(source: &str) -> String {
    let mut out = String::new();
    for (i, line) in source.lines().enumerate() {
        out.push_str(&" ".repeat(i * 7 % 11));
        out.push_str(line.trim_start());
        out.push('\n');
    }
    out
}

#[test]
fn a_scrambled_story_is_laid_out_again_and_plays_the_same() {
    let corpus = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../tests/tier1-native");
    let mut cases: Vec<_> = std::fs::read_dir(corpus)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|dir| dir.join("story.brink").is_file())
        .collect();
    cases.sort();
    assert!(cases.len() > 20, "only {} cases found", cases.len());

    let scratch = std::env::temp_dir().join(format!("brink-native-format-{}", std::process::id()));
    for case in &cases {
        let name = case.file_name().unwrap().to_string_lossy();
        let copy = scratch.join(&*name);
        std::fs::create_dir_all(&copy).unwrap();
        for file in std::fs::read_dir(case).unwrap() {
            let file = file.unwrap().path();
            let text = std::fs::read_to_string(&file).unwrap();
            let path = copy.join(file.file_name().unwrap());
            let text = if file.extension().is_some_and(|ext| ext == "brink") {
                let shown = path.to_string_lossy();
                let tidy = brink_ide::format(&shown, &text, None).unwrap();
                let again = brink_ide::format(&shown, &scrambled(&text), None).unwrap();
                assert_eq!(again, tidy, "{name}");
                again
            } else {
                text
            };
            std::fs::write(path, text).unwrap();
        }
        let expected = load_golden_transcript(&case.join("expected.txt"), &name).unwrap();
        assert_eq!(
            run_native_transcript(&copy.join("story.brink")).as_ref(),
            Ok(&expected),
            "{name}"
        );
    }
    std::fs::remove_dir_all(scratch).unwrap();
}
