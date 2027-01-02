//! Compile a story to ink JSON, in the layout ink's own compiler gives it.
//!
//! For checking that layout against ink's, in `.brink` stories too. What authors
//! use is [`brink_compiler::project::compile_ink_json`], which only takes strict
//! ink.

use std::path::Path;

use brink_compiler::project::{self, ProjectFolder};
use brink_db::{LirProduct, ProjectDb};
use brink_environment::OptionOverrides;
use brink_ir::lir;
use brink_json::InkJson;
use brink_source_tree::Language;

/// Why a story has no ink JSON.
#[derive(Debug, thiserror::Error)]
pub enum InkJsonError {
    /// It isn't ready to compile, or the messages of its errors, one per line.
    #[error("{0}")]
    Compile(String),
    #[error("{0}")]
    Emit(#[from] brink_codegen_json::EmitError),
}

/// Compile the `.ink` or `.brink` story at `entry`.
///
/// # Errors
///
/// See [`InkJsonError`].
pub fn compile_to_ink_json(entry: &Path) -> Result<InkJson, InkJsonError> {
    let program = lower(entry)?;
    Ok(brink_codegen_json::emit(&program)?)
}

fn lower(entry: &Path) -> Result<std::sync::Arc<lir::Program>, InkJsonError> {
    let product = match Language::of(entry) {
        Language::Ink => ink_layout(entry),
        Language::Native => native_layout(entry),
    }
    .map_err(InkJsonError::Compile)?;
    product.program.ok_or_else(|| {
        let errors = product.errors.iter();
        let lines: Vec<String> = errors
            .map(|e| format!("{:?} {:?}: {}", e.code, e.range, e.message))
            .collect();
        InkJsonError::Compile(lines.join("\n"))
    })
}

fn ink_layout(entry: &Path) -> Result<LirProduct, String> {
    let (folder, _) = ProjectFolder::of(entry);
    let project = project::open(&folder, &folder.key(entry), &OptionOverrides::default())
        .map_err(|error| error.to_string())?;
    project.ink_layout().map_err(|error| error.to_string())
}

/// The layout of one file, without the library that a `.brink` project has. The
/// library uses things that ink lacks, so with it no story could be written as
/// ink JSON.
fn native_layout(entry: &Path) -> Result<LirProduct, String> {
    let text = std::fs::read_to_string(entry).map_err(|error| error.to_string())?;
    let mut db = ProjectDb::new();
    db.set_file("story.brink", text);
    db.set_entry("story.brink");
    db.ink_layout()
        .cloned()
        .ok_or_else(|| "no main file".to_owned())
}
