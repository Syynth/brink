//! Write ink JSON for every `story.ink` under a folder, for
//! `tools/inkjs-oracle/compare-ink-json.mjs`.
//!
//! `emit_ink_json <stories> <out>` writes `<out>/<case>/out.json`, or
//! `err.txt` for a story that doesn't compile.
#![allow(clippy::print_stdout)]

use std::error::Error;
use std::path::PathBuf;

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    let [root, out] = args.as_slice() else {
        return Err("usage: emit_ink_json <stories> <out>".into());
    };
    let (mut written, mut failed) = (0, 0);
    for entry in brink_source_tree::Walk::new(root).flatten() {
        if entry.file_name() != "story.ink" {
            continue;
        }
        let case = entry.path().parent().unwrap_or(root).strip_prefix(root)?;
        let dir = out.join(case);
        std::fs::create_dir_all(&dir)?;
        match brink_test_harness::ink_json::compile_to_ink_json(entry.path()) {
            Ok(json) => {
                written += 1;
                std::fs::write(dir.join("out.json"), serde_json::to_string(&json)?)?;
            }
            Err(error) => {
                failed += 1;
                std::fs::write(dir.join("err.txt"), error.to_string())?;
            }
        }
    }
    println!("{written} written, {failed} failed");
    Ok(())
}
