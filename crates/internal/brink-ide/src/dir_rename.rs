//! Atomic directory rename / move with `INCLUDE`-reference rewriting (#314).
//!
//! Renaming or moving a *directory* relocates every file under it at once. Doing
//! that as a loop over [`rename_file`](crate::file_rename::rename_file) is
//! subtly wrong: each per-file rename resolves its sibling includes against an
//! *intermediate* project state (some files moved, some not), so an
//! intra-folder include can be rewritten twice or against a path that only
//! momentarily exists. [`rename_dir`] instead computes every edit against **one
//! pre-move snapshot** (see [`crate::include_moves`]).
//!
//! The op is pure — it returns the edits; the caller writes the new files,
//! removes the old ones, and applies the edits in the others. It runs the same
//! op-agnostic safe-by-default breakage gate as #316: the post-move project is
//! re-analyzed as a whole (files at their *new* keys) and any introduced
//! diagnostic (e.g. a divert that would dangle) surfaces in the report.

use brink_db::ProjectDb;
use std::collections::BTreeMap;

use crate::file_edit::FileEdit;
use crate::include_moves::move_edits;
use crate::structural_result::IntroducedDiagnostic;

/// Errors from a directory rename/move.
#[derive(Debug, thiserror::Error)]
pub enum DirRenameError {
    #[error("no files found under directory '{0}'")]
    NotFound(String),
    #[error("a file already exists at '{0}'")]
    DestinationExists(String),
}

/// One moved file's rewritten content at its new path.
///
/// The caller writes `new_source` at `new_path` and removes `old_path`.
/// `new_source` already carries the file's own outbound-include rewrites.
pub struct MovedFile {
    /// The file's project-relative path before the move.
    pub old_path: String,
    /// The file's project-relative path after the move.
    pub new_path: String,
    /// The moved file's full source with the `INCLUDE` paths that the move
    /// changes rewritten (byte-identical to the old source if none do).
    pub new_source: String,
}

/// The result of an atomic directory rename/move (#314) — the multi-file analog
/// of [`StructuralResult`](crate::structural_result::StructuralResult).
///
/// `moved_files` are the relocated files (each carrying its new path + rewritten
/// source); `cross_file_edits` are the `INCLUDE` rewrites in files that
/// stay put. `safe` / `introduced` are the shared safe-by-default breakage gate:
/// `introduced.is_empty()` ⇒ `safe` ⇒ apply directly, otherwise the caller shows
/// the breakage report and applies only on an explicit force.
pub struct DirMoveResult {
    /// Every file relocated by the move, in deterministic (old-path) order.
    pub moved_files: Vec<MovedFile>,
    /// Reference edits in files *outside* the moved directory.
    pub cross_file_edits: Vec<FileEdit>,
    /// True when the move introduces no new diagnostics.
    pub safe: bool,
    /// Diagnostics present after the move but not before. Empty ⇒ `safe`.
    pub introduced: Vec<IntroducedDiagnostic>,
}

/// True when `path` lies under the directory `prefix` — i.e. `path` starts with
/// `prefix/`. A bare-name `prefix` still matches `prefix/child.ink`. The exact
/// file `prefix` itself is *not* under it (dir renames operate on contents).
fn under_dir(path: &str, prefix: &str) -> bool {
    let mut with_slash = String::with_capacity(prefix.len() + 1);
    with_slash.push_str(prefix);
    with_slash.push('/');
    path.starts_with(&with_slash)
}

/// Map a path under `old_prefix` to the same relative position under
/// `new_prefix`. `path` must satisfy [`under_dir(path, old_prefix)`](under_dir).
fn remap_path(path: &str, old_prefix: &str, new_prefix: &str) -> String {
    let rest = &path[old_prefix.len() + 1..]; // skip "old_prefix/"
    if new_prefix.is_empty() {
        rest.to_owned()
    } else {
        format!("{new_prefix}/{rest}")
    }
}

/// Rename (or move) the directory `old_prefix` to `new_prefix`, relocating every
/// file under it and rewriting every `INCLUDE` affected by the move — computed
/// against one pre-move snapshot so all rewrites are mutually consistent.
///
/// Pure: returns the edits, applies nothing. The caller writes each moved file's
/// `new_source` at its `new_path`, removes the old paths, and applies the
/// inbound `cross_file_edits`.
///
/// # Errors
/// [`DirRenameError::NotFound`] if no file lives under `old_prefix`;
/// [`DirRenameError::DestinationExists`] if any moved file's destination path is
/// already occupied by a file that is not itself moving.
pub fn rename_dir(
    db: &ProjectDb,
    old_prefix: &str,
    new_prefix: &str,
) -> Result<DirMoveResult, DirRenameError> {
    let old_prefix = old_prefix.trim_end_matches('/');
    let new_prefix = new_prefix.trim_end_matches('/');

    // 1. Resolve the moved set against the pre-move snapshot: old path → new
    //    path, deterministically ordered by old path (BTreeMap keys).
    let mut moved: BTreeMap<String, String> = BTreeMap::new();
    for fid in db.file_ids() {
        let Some(path) = db.file_path(fid) else {
            continue;
        };
        if under_dir(path, old_prefix) {
            moved.insert(path.to_owned(), remap_path(path, old_prefix, new_prefix));
        }
    }
    if moved.is_empty() {
        return Err(DirRenameError::NotFound(old_prefix.to_owned()));
    }
    if old_prefix == new_prefix {
        // No-op move: every file keeps its path and content.
        return Ok(no_op_result(db, &moved));
    }

    // Destination collision: a new path already taken by a non-moving file.
    for new_path in moved.values() {
        if let Some(existing) = db.file_id(new_path) {
            let existing_path = db.file_path(existing).unwrap_or_default();
            if !moved.contains_key(existing_path) {
                return Err(DirRenameError::DestinationExists(new_path.clone()));
            }
        }
    }

    let mut edits = move_edits(db, &moved);
    let moved_files = moved
        .into_iter()
        .filter_map(|(old_path, new_path)| {
            let new_source = edits.moved_sources.remove(&old_path)?;
            Some(MovedFile {
                old_path,
                new_path,
                new_source,
            })
        })
        .collect();
    Ok(DirMoveResult {
        moved_files,
        cross_file_edits: edits.cross_file_edits,
        safe: edits.introduced.is_empty(),
        introduced: edits.introduced,
    })
}

/// The no-op result for a move whose destination equals its source: every file
/// keeps its path and content, no edits, trivially safe.
fn no_op_result(db: &ProjectDb, moved: &BTreeMap<String, String>) -> DirMoveResult {
    let mut moved_files = Vec::new();
    for old_path in moved.keys() {
        let source = db
            .file_id(old_path)
            .and_then(|id| db.source(id))
            .unwrap_or_default()
            .to_owned();
        moved_files.push(MovedFile {
            old_path: old_path.clone(),
            new_path: old_path.clone(),
            new_source: source,
        });
    }
    DirMoveResult {
        moved_files,
        cross_file_edits: Vec::new(),
        safe: true,
        introduced: Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::rename_dir;
    use crate::session::IdeSession;

    fn session(files: &[(&str, &str)]) -> IdeSession {
        let mut s = IdeSession::new();
        for (path, src) in files {
            s.update_and_analyze(path, (*src).to_owned());
        }
        s
    }

    /// The rewritten source of the moved file at `new_path`.
    fn moved_src<'a>(r: &'a super::DirMoveResult, new_path: &str) -> &'a str {
        r.moved_files
            .iter()
            .find(|m| m.new_path == new_path)
            .map(|m| m.new_source.as_str())
            .expect("moved file present")
    }

    #[test]
    fn rename_dir_rewrites_inbound_includes_from_outside() {
        // main.ink (outside) includes into the folder; renaming chapters/ →
        // parts/ must re-point main's INCLUDE.
        let s = session(&[
            ("main.ink", "INCLUDE chapters/one.ink\n-> END\n"),
            ("chapters/one.ink", "=== one ===\n-> END\n"),
        ]);
        let r = rename_dir(s.db(), "chapters", "parts").unwrap();
        assert_eq!(r.moved_files.len(), 1);
        assert_eq!(r.moved_files[0].new_path, "parts/one.ink");
        assert_eq!(r.cross_file_edits.len(), 1);
        assert_eq!(r.cross_file_edits[0].new_text, "parts/one.ink");
        assert!(
            r.safe,
            "clean rename should be safe: {:?}",
            r.introduced_msgs()
        );
    }

    /// Modules are named after where they are in the source folder, and the check
    /// of a move has to name them like that too.
    #[test]
    fn rename_dir_in_a_source_folder_is_safe() {
        let mut db = brink_db::ProjectDb::new();
        db.set_native_root(Some("game".to_owned()));
        for (path, text) in [
            ("game/lib.brink", "pub fn two(): int {\n  return 2;\n}\n"),
            (
                "game/old/main.brink",
                "use story::lib::{two};\nflow main() {\n  {two()} -> END\n}\n",
            ),
        ] {
            db.set_file(path, text.to_owned());
        }
        db.set_entry("game/old/main.brink");
        let before = &db.analysis().diagnostics;
        assert!(before.is_empty(), "{before:?}");
        let moved = rename_dir(&db, "game/old", "game/new").unwrap();
        assert!(moved.safe, "{:?}", moved.introduced_msgs());
    }

    #[test]
    fn rename_dir_rewrites_moved_files_outbound_includes() {
        // A file inside the folder includes a file OUTSIDE it (../lib.ink). After
        // the folder moves deeper the relative path must be recomputed.
        let s = session(&[
            ("lib.ink", "=== helper ===\n-> END\n"),
            ("chapters/one.ink", "INCLUDE ../lib.ink\n-> END\n"),
        ]);
        let r = rename_dir(s.db(), "chapters", "book/chapters").unwrap();
        let src = moved_src(&r, "book/chapters/one.ink");
        assert!(
            src.contains("INCLUDE ../../lib.ink"),
            "outbound include not recomputed for deeper move: {src}"
        );
    }

    #[test]
    fn rename_dir_keeps_intra_folder_sibling_includes_consistent() {
        // The looped-rename bug: two siblings in the folder include each other.
        // Against one snapshot the sibling includes stay stable (same relative
        // path) — never rewritten against an intermediate half-moved state.
        let s = session(&[
            ("chapters/one.ink", "INCLUDE two.ink\n=== one ===\n-> END\n"),
            ("chapters/two.ink", "INCLUDE one.ink\n=== two ===\n-> END\n"),
        ]);
        let r = rename_dir(s.db(), "chapters", "parts").unwrap();
        let one = moved_src(&r, "parts/one.ink");
        let two = moved_src(&r, "parts/two.ink");
        // Both siblings move together, so the bare-name sibling include is
        // unchanged — and definitely not mangled to a `../chapters/…` path.
        assert!(
            one.contains("INCLUDE two.ink"),
            "sibling include should stay bare: {one}"
        );
        assert!(
            two.contains("INCLUDE one.ink"),
            "sibling include should stay bare: {two}"
        );
        assert!(!one.contains("chapters"), "stale folder leaked: {one}");
        assert!(!two.contains("chapters"), "stale folder leaked: {two}");
        assert!(r.safe, "sibling-consistent rename should be safe");
    }

    #[test]
    fn rename_dir_intra_folder_sibling_with_subdir_recomputed() {
        // A sibling include that crosses a sub-directory within the folder is
        // recomputed once against the pre-move snapshot: moving the folder does
        // not change the *relative* geometry between the two moved files, so the
        // include text is preserved exactly.
        let s = session(&[
            ("chapters/a/one.ink", "INCLUDE ../b/two.ink\n-> END\n"),
            ("chapters/b/two.ink", "=== two ===\n-> END\n"),
        ]);
        let r = rename_dir(s.db(), "chapters", "parts").unwrap();
        let one = moved_src(&r, "parts/a/one.ink");
        assert!(
            one.contains("INCLUDE ../b/two.ink"),
            "intra-folder subdir include should be preserved: {one}"
        );
    }

    #[test]
    fn rename_dir_gate_does_not_report_preexisting_diagnostics() {
        // Safe-by-default gate must *diff* — a diagnostic that was already
        // present before the move (here an unresolved divert to a knot that
        // never existed) is not fabricated as "introduced" by the move. A
        // content-preserving atomic dir move introduces nothing new, so the
        // result is safe even though the project itself is not clean.
        let s = session(&[
            ("main.ink", "-> nowhere\n"),
            ("chapters/one.ink", "=== one ===\n-> END\n"),
        ]);
        // `-> nowhere` is an unresolved divert (E024) present BEFORE and AFTER.
        assert!(
            s.analysis()
                .unwrap()
                .diagnostics
                .iter()
                .any(|d| d.code.as_str() == "E024"),
            "precondition: pre-existing E024 must be present"
        );
        let r = rename_dir(s.db(), "chapters", "parts").unwrap();
        assert!(
            r.safe,
            "pre-existing diagnostic must not be reported as introduced: {:?}",
            r.introduced_msgs()
        );
        assert!(r.introduced.is_empty());
    }

    #[test]
    fn rename_dir_gate_reports_breakage_when_a_moved_file_drops_a_divert_target() {
        // A genuine introduced-diagnostic path for the shared #316 gate: build
        // the post-move projection so that a divert loses its target, and prove
        // the gate surfaces the newly-introduced E024. We drive the gate helper
        // directly with a projection that *omits* a knot an outside file diverts
        // to — the same diff the op runs, exercised on a breaking projection.
        let mut s = IdeSession::new();
        // Baseline: main diverts to `target`, which exists in chapters/one.ink.
        s.update_and_analyze("main.ink", "-> target\n".to_owned());
        s.update_and_analyze("chapters/one.ink", "=== target ===\n-> END\n".to_owned());
        // Baseline is clean (the divert resolves).
        assert!(
            s.analysis()
                .unwrap()
                .diagnostics
                .iter()
                .all(|d| d.code.as_str() != "E024"),
            "precondition: baseline divert resolves"
        );

        // A move in which the file lost its `target` knot: the divert now dangles,
        // and the gate must report the new E024.
        let mut after = s.db().copy();
        after.remove_file("chapters/one.ink");
        after.set_file("parts/one.ink", "=== other ===\n-> END\n".to_owned());
        let introduced = crate::structural_result::introduced_diagnostics(s.db(), &after);
        assert!(
            introduced.iter().any(|d| d.code.as_str() == "E024"),
            "gate should report the introduced dangling divert: {:?}",
            introduced.iter().map(|d| &d.message).collect::<Vec<_>>()
        );
    }

    #[test]
    fn rename_dir_errors_when_no_files_under_prefix() {
        let s = session(&[("a.ink", "-> END\n")]);
        assert!(rename_dir(s.db(), "ghost", "x").is_err());
    }

    #[test]
    fn rename_dir_errors_on_destination_collision() {
        let s = session(&[
            ("chapters/one.ink", "-> END\n"),
            ("parts/one.ink", "-> END\n"),
        ]);
        // parts/one.ink already exists and is not itself moving.
        assert!(rename_dir(s.db(), "chapters", "parts").is_err());
    }

    #[test]
    fn rename_dir_all_edits_against_one_snapshot_are_consistent() {
        // The paths all start at main's folder (#3837), so they change for the
        // files that move, whichever file they are in.
        let s = session(&[
            ("main.ink", "INCLUDE chapters/intro.ink\n-> END\n"),
            ("lib.ink", "=== helper ===\n-> END\n"),
            (
                "chapters/intro.ink",
                "INCLUDE lib.ink\nINCLUDE chapters/scene.ink\n-> END\n",
            ),
            ("chapters/scene.ink", "=== scene ===\n-> END\n"),
        ]);
        let r = rename_dir(s.db(), "chapters", "book/chapters").unwrap();

        // Inbound: main re-points into the new folder.
        assert_eq!(r.cross_file_edits.len(), 1);
        assert_eq!(r.cross_file_edits[0].new_text, "book/chapters/intro.ink");

        assert_eq!(
            moved_src(&r, "book/chapters/intro.ink"),
            "INCLUDE lib.ink\nINCLUDE book/chapters/scene.ink\n-> END\n"
        );
        assert!(
            r.safe,
            "consistent move should be safe: {:?}",
            r.introduced_msgs()
        );
    }

    #[test]
    fn rename_dir_with_the_main_file_in_it_rewrites_the_others() {
        let s = session(&[
            (
                "story/main.ink",
                "INCLUDE a.ink\nINCLUDE ../lib/one.ink\n-> END\n",
            ),
            ("story/a.ink", "=== a ===\n-> END\n"),
            ("lib/one.ink", "INCLUDE ../lib/two.ink\n"),
            ("lib/two.ink", "=== two ===\n-> END\n"),
        ]);
        let r = rename_dir(s.db(), "story", "books/first").unwrap();
        assert_eq!(
            moved_src(&r, "books/first/main.ink"),
            "INCLUDE a.ink\nINCLUDE ../../lib/one.ink\n-> END\n"
        );
        let edits: Vec<_> = r.cross_file_edits.iter().map(|e| &*e.new_text).collect();
        assert_eq!(edits, ["../../lib/two.ink"]);
        assert!(r.safe, "{:?}", r.introduced_msgs());
    }

    impl super::DirMoveResult {
        fn introduced_msgs(&self) -> Vec<String> {
            self.introduced.iter().map(|d| d.message.clone()).collect()
        }
    }
}
