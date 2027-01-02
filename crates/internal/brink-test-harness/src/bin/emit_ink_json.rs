//! Write ink JSON for every `story.ink` under a folder, for
//! `tools/inkjs-oracle/compare-ink-json.mjs`.
//!
//! `emit_ink_json <stories> <out>` writes `<out>/<case>/out.json`, or
//! `err.txt` for a story that doesn't compile.
#![allow(clippy::print_stdout)]

use std::error::Error;
use std::path::{Path, PathBuf};

use brink_compiler::CompileError;
use brink_compiler::project::{ProjectFolder, compile_ink_json, open};
use brink_environment::OptionOverrides;

/// What `brink compile` writes.
fn compile(story: &Path) -> Result<String, CompileError> {
    let (folder, _) = ProjectFolder::of(story);
    let project = open(&folder, &folder.key(story), &OptionOverrides::default())?;
    Ok(compile_ink_json(&project)?.json)
}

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
        match compile(entry.path()) {
            Ok(json) => {
                written += 1;
                std::fs::write(dir.join("out.json"), json)?;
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
