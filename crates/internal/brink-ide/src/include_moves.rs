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

use brink_db::{AnalysisOptions, ProjectDb, compute_relative_path, resolve_include_path};
use brink_ir::FileId;
use rowan::TextRange;

use crate::rename::FileEdit;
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
pub(crate) fn move_edits(db: &ProjectDb, moved: &BTreeMap<String, String>) -> MoveEdits {
    let mut moved_sources = BTreeMap::new();
    let mut cross_file_edits = Vec::new();
    let mut projection = BTreeMap::new();
    let mut edits = include_edits(db, moved);
    for file in db.file_ids() {
        let (Some(path), Some(source)) = (db.file_path(file), db.source(file)) else {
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
        introduced: introduced(db, moved, &projection),
    }
}

fn include_edits(
    db: &ProjectDb,
    moved: &BTreeMap<String, String>,
) -> BTreeMap<FileId, Vec<(TextRange, String)>> {
    let after = |path: &str| moved.get(path).map_or(path, String::as_str).to_owned();
    let mains = db.main_paths_after(after);
    let mut edits: BTreeMap<FileId, Vec<(TextRange, String)>> = BTreeMap::new();
    for file in db.file_ids() {
        let (Some(hir), Some(main)) = (db.hir(file), mains.get(&file)) else {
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
            let path = compute_relative_path(main, &target);
            edits.entry(file).or_default().push((site.path_range, path));
        }
    }
    edits
}

/// Analyze the whole project as it is after the move, `projection`, and return
/// the diagnostics it didn't have before (#316).
fn introduced(
    db: &ProjectDb,
    moved: &BTreeMap<String, String>,
    projection: &BTreeMap<String, String>,
) -> Vec<IntroducedDiagnostic> {
    let entry = db.entry().and_then(|entry| db.file_path(entry));
    let entry = entry.map(|entry| moved.get(entry).map_or(entry, String::as_str));
    let options = db.analysis_options();
    let moved_db = project_of(projection, entry, options.clone());
    introduced_diagnostics(
        (db.analysis(), db),
        (moved_db.analysis(), &moved_db),
        &options.lints,
    )
}

/// A project of these files, with `entry` as its main file.
pub(crate) fn project_of(
    files: &BTreeMap<String, String>,
    entry: Option<&str>,
    options: AnalysisOptions,
) -> ProjectDb {
    let mut db = ProjectDb::new();
    for (path, source) in files {
        db.update_file(path, source.clone());
    }
    if let Some(entry) = entry {
        db.set_entry(entry);
    }
    // The defaults would judge the files by other settings (#1553).
    db.set_analysis_options(options);
    db
}

/// `source` with `edits` made, which are in order and don't overlap.
fn apply(source: &str, edits: &[(TextRange, String)]) -> String {
    let mut out = source.to_owned();
    for (range, text) in edits.iter().rev() {
        out.replace_range(std::ops::Range::<usize>::from(*range), text);
    }
    out
}
