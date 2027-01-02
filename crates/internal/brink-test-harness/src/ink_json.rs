//! Compile a story to ink JSON, in the layout ink's own compiler gives it.
//!
//! For checking that layout against ink's, in `.brink` stories too. What authors
//! use is [`brink_compiler::project::compile_ink_json`], which only takes strict
//! ink.

use std::path::Path;

use brink_driver::{Driver, RealFs};
use brink_ir::lir;
use brink_json::InkJson;
use brink_source_tree::Language;

/// Why a story has no ink JSON.
#[derive(Debug, thiserror::Error)]
pub enum InkJsonError {
    #[error("{0}")]
    Load(#[from] brink_driver::DiscoverError),
    /// The messages of its errors, one per line.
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
    let mut driver = Driver::new();
    let (root, _) = brink_driver::native_source_root_with_warnings(entry);
    let key = if Language::of(entry) == Language::Native {
        driver.discover_native(&RealFs::new(&root))?;
        brink_driver::relative_key(&root, entry)
    } else {
        let key = entry.to_string_lossy().into_owned();
        driver.discover(&key, |path| std::fs::read_to_string(path))?;
        driver
            .db_mut()
            .set_ink_root(Some(root.to_string_lossy().into_owned()));
        key
    };
    driver.db_mut().set_entry(&key);
    let product = driver.db().ink_layout().cloned().unwrap_or_default();
    match product.program {
        Some(program) if product.errors.is_empty() => Ok(program),
        _ => {
            let errors = product.errors.iter();
            let lines: Vec<String> = errors
                .map(|e| format!("{:?} {:?}: {}", e.code, e.range, e.message))
                .collect();
            Err(InkJsonError::Compile(lines.join("\n")))
        }
    }
}
