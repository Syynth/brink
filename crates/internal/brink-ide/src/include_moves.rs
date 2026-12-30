//! The `INCLUDE` edits that moving files takes, for
//! [`rename_file`](crate::file_rename::rename_file) and
//! [`rename_dir`](crate::dir_rename::rename_dir).
//!
//! `INCLUDE` paths start at the folder of the story's main file, whichever file
//! they are in (#3837). So a move changes the paths that name a moved file, and
//! moving the main file to another folder changes every path in its story. The
//! edits are worked out for all files together, from the project as it is before
//! the move.

use std::collections::BTreeMap;

use brink_db::{compute_relative_path, resolve_include_path};
use brink_ir::{FileId, InkProvenanceResolver, Provenance};
use brink_syntax::SyntaxNode;
use brink_syntax::ast::{AstNode as _, IncludeStmt};
use rowan::TextRange;

use crate::rename::FileEdit;
use crate::session::IdeSession;
use crate::structural_result::{IntroducedDiagnostic, introduced_diagnostics};

/// What a move does to the files' text.
pub(crate) struct MoveEdits {
    /// Each moved file's text, by its path before the move.
    pub moved_sources: BTreeMap<String, String>,
    /// The edits in files that stay where they are.
    pub cross_file_edits: Vec<FileEdit>,
    /// Diagnostics that are there after the move but not before.
    pub introduced: Vec<IntroducedDiagnostic>,
}

/// Work out the edits for moving files, where `moved` has each one's path and
/// its new path.
pub(crate) fn move_edits(session: &IdeSession, moved: &BTreeMap<String, String>) -> MoveEdits {
    let mut moved_sources = BTreeMap::new();
    let mut cross_file_edits = Vec::new();
    let mut projection = BTreeMap::new();
    let mut edits = include_edits(session, moved);
    for file in session.db().file_ids() {
        let (Some(path), Some(source)) = (session.file_path(file), session.source(file)) else {
            continue;
        };
        let edits = edits.remove(&file).unwrap_or_default();
        let source = apply(source, &edits);
        if let Some(new_path) = moved.get(path) {
            projection.insert(new_path.clone(), source.clone());
            moved_sources.insert(path.to_owned(), source);
        } else {
            projection.insert(path.to_owned(), source);
            cross_file_edits.extend(edits.into_iter().map(|(range, new_text)| FileEdit {
                file,
                range,
                new_text,
            }));
        }
    }
    MoveEdits {
        moved_sources,
        cross_file_edits,
        introduced: introduced(session, moved, &projection),
    }
}

fn include_edits(
    session: &IdeSession,
    moved: &BTreeMap<String, String>,
) -> BTreeMap<FileId, Vec<(TextRange, String)>> {
    let db = session.db();
    let after = |path: &str| moved.get(path).map_or(path, String::as_str).to_owned();
    let mains = db.main_paths_after(after);
    let mut edits: BTreeMap<FileId, Vec<(TextRange, String)>> = BTreeMap::new();
    for file in db.file_ids() {
        let (Some(hir), Some(root), Some(main)) = (
            session.hir(file),
            session.syntax_root(file),
            mains.get(&file),
        ) else {
            continue;
        };
        for site in hir
            .includes
            .iter()
            .filter(|site| !site.file_path.is_empty())
        {
            let Some(target) = db.resolve_include(file, &site.file_path) else {
                continue;
            };
            let target = after(&target);
            if resolve_include_path(main, &site.file_path) == target {
                continue;
            }
            if let Some(range) = include_path_range(file, site.ptr, &root) {
                let path = compute_relative_path(main, &target);
                edits.entry(file).or_default().push((range, path));
            }
        }
    }
    edits
}

/// Analyze the whole project as it is after the move, `projection`, and return
/// the diagnostics it didn't have before (#316).
fn introduced(
    session: &IdeSession,
    moved: &BTreeMap<String, String>,
    projection: &BTreeMap<String, String>,
) -> Vec<IntroducedDiagnostic> {
    let Some(baseline) = session.analysis() else {
        return Vec::new();
    };
    let db = session.db();
    let entry = db.entry().and_then(|entry| db.file_path(entry));
    let entry = entry.map(|entry| moved.get(entry).map_or(entry, String::as_str));
    let (analysis, db) = session.analyze_projection(projection, entry);
    let options = session.analysis_options();
    introduced_diagnostics(
        baseline,
        &analysis,
        &db,
        options.type_policy(),
        &options.lints,
    )
}

/// The exact range of an `INCLUDE`'s path, resolved against the file's parse
/// root.
fn include_path_range(file: FileId, ptr: Provenance, root: &SyntaxNode) -> Option<TextRange> {
    let statement: IncludeStmt = InkProvenanceResolver::new(file, root).resolve_ast(ptr)?;
    Some(statement.file_path()?.syntax().text_range())
}

/// `source` with `edits` made, which are in order and don't overlap.
fn apply(source: &str, edits: &[(TextRange, String)]) -> String {
    let mut out = source.to_owned();
    for (range, text) in edits.iter().rev() {
        out.replace_range(std::ops::Range::<usize>::from(*range), text);
    }
    out
}
