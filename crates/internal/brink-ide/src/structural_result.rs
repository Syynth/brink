//! The unified result type for every mutating structural op (#316).
//!
//! Rename, move, promote, demote, reorder, file-rename, and delete all return a
//! single [`StructuralResult`]: the rewritten primary-file source plus any
//! cross-file reference edits, carrying the safe-by-default breakage gate
//! (`safe` + `introduced_diagnostics`). Reorders — which change no qualification
//! — are trivially safe and skip the overlay reanalysis. Every other op runs the
//! op-agnostic [`gate`] to surface the diagnostics it would introduce.

use std::collections::BTreeMap;

use brink_db::ProjectDb;
use brink_ir::{DiagnosticCode, FileId, Severity};

use crate::file_edit::{FileEdit, edited_files};
use brink_ir::LineIndex;

/// A diagnostic an op *would introduce* — present after the edit but not before.
/// Carries everything the studio's breakage report needs to render and navigate
/// (1-based line/col, matching the CLI's `DiagEntry`).
#[derive(Debug)]
pub struct IntroducedDiagnostic {
    pub severity: Severity,
    pub code: DiagnosticCode,
    pub message: String,
    /// Project-relative path of the file the diagnostic lands in.
    pub path: String,
    /// 1-based line of the diagnostic's start.
    pub line: u32,
    /// 1-based column of the diagnostic's start.
    pub col: u32,
}

/// The unified output of a structural op.
///
/// `new_source` is the rewritten content of the primary file (the file the op
/// acted on); `cross_file_edits` are the reference rewrites that land in *other*
/// files. `introduced.is_empty()` ⇒ `safe` ⇒ the edits apply directly;
/// otherwise the caller shows a breakage report and applies only on force —
/// for the ops that honour that contract, namely the editor's inline (F2)
/// symbol rename and its dedicated widget (decision-log "Studio symbol Rename
/// is safe-by-default with an in-place breakage report", #305). The Binder's
/// file/folder rename (`applyRename`/`applyDirRename`, #2918) is a floor
/// exception: it applies an unsafe result directly (no force gate) and
/// reports the breakage only after the fact, via a `warning`-severity
/// notification (`docs/studio-shell-spec.md` §7.5) — there is no
/// confirm/force affordance on the Binder's inline tree rename to hang a
/// preflight off of.
pub struct StructuralResult {
    /// The new full source text for the primary file (`None` for ops, like a
    /// pure delete with no rewritten remainder, that produce no primary source —
    /// in practice always `Some` for the current ops).
    pub new_source: Option<String>,
    /// Reference edits in other files that must be applied.
    pub cross_file_edits: Vec<FileEdit>,
    /// True when the op introduces no new diagnostics.
    pub safe: bool,
    /// Diagnostics present after the op but not before. Empty ⇒ `safe`.
    pub introduced: Vec<IntroducedDiagnostic>,
}

impl StructuralResult {
    /// A trivially-safe result: no reanalysis, no introduced diagnostics. Used by
    /// reorders (which change no qualification) and other no-op-safe rewrites.
    #[must_use]
    pub fn safe_source(new_source: String) -> Self {
        Self {
            new_source: Some(new_source),
            cross_file_edits: Vec::new(),
            safe: true,
            introduced: Vec::new(),
        }
    }
}

/// The op-agnostic safe-by-default gate (#316): make `edits` to a copy of the
/// project, and return the diagnostics that it has and the project doesn't. The
/// caller gives all of the edits, in its primary file and in others.
#[must_use]
pub fn gate(db: &ProjectDb, edits: &[FileEdit]) -> Vec<IntroducedDiagnostic> {
    introduced_by(db, edited_files(db, edits))
}

/// [`gate`] for ops that rewrite their primary file as a whole: `primary_path`
/// gets `new_source`, and `cross_file_edits` are made in the other files.
#[must_use]
pub fn gate_with_source(
    db: &ProjectDb,
    primary_path: &str,
    new_source: &str,
    cross_file_edits: &[FileEdit],
) -> Vec<IntroducedDiagnostic> {
    let mut edited = edited_files(db, cross_file_edits);
    edited.insert(primary_path.to_owned(), new_source.to_owned());
    introduced_by(db, edited)
}

/// The diagnostics that the project would have with this text in these files, and
/// doesn't have now.
fn introduced_by(db: &ProjectDb, edited: BTreeMap<String, String>) -> Vec<IntroducedDiagnostic> {
    let mut after = db.copy();
    for (path, text) in edited {
        after.set_file(&path, text);
    }
    introduced_diagnostics(db, &after)
}

/// The diagnostics that `after` has and `before` doesn't. They are matched by code
/// and message, and two of the same count as two. Syntax and lowering errors count
/// too. Paths and places are those in `after`.
///
/// Each has the severity that the project's `[lints]` give it (#1367).
pub(crate) fn introduced_diagnostics(
    before: &ProjectDb,
    after: &ProjectDb,
) -> Vec<IntroducedDiagnostic> {
    let lints = &after.analysis_options().lints;
    let mut baseline: BTreeMap<(&str, &str), i32> = BTreeMap::new();
    for d in before.analysis().diagnostics.iter().chain(per_file(before)) {
        *baseline
            .entry((d.code.as_str(), d.message.as_str()))
            .or_default() += 1;
    }

    let mut introduced = Vec::new();
    for d in after.analysis().diagnostics.iter().chain(per_file(after)) {
        let count = baseline
            .entry((d.code.as_str(), d.message.as_str()))
            .or_default();
        if *count > 0 {
            *count -= 1;
            continue;
        }
        // Suppressed by `[lints] allow` — not an introduced diagnostic,
        // because it is not a diagnostic (#3173).
        let Some(severity) = brink_db::effective_severity(d.code, lints) else {
            continue;
        };
        let path = after.file_path(d.file).unwrap_or_default().to_owned();
        let src = after.source(d.file).unwrap_or_default();
        let (line, col) = LineIndex::new(src).line_col(d.range.start());
        introduced.push(IntroducedDiagnostic {
            severity,
            code: d.code,
            message: d.message.clone(),
            path,
            line: line + 1,
            col: col + 1,
        });
    }
    introduced
}

/// The syntax and lowering diagnostics of every file, in a fixed order.
fn per_file(db: &ProjectDb) -> impl Iterator<Item = &brink_ir::Diagnostic> {
    let mut files: Vec<FileId> = db.file_ids().collect();
    files.sort_by_key(|file| file.0);
    files
        .into_iter()
        .filter_map(|file| db.file_diagnostics(file))
        .flatten()
}

#[cfg(test)]
mod tests {
    use super::*;
    use brink_db::{AnalysisOptions, LintPolicy};

    /// #1367: the severity is the one that the project gives the diagnostic.
    #[test]
    fn a_new_diagnostic_has_the_projects_severity() {
        let severity = |lints| {
            let mut db = ProjectDb::new();
            let text = "VAR gold = 1\n~ gold = 2\n-> END\n";
            db.set_file("main.ink", text.to_owned());
            db.set_analysis_options(AnalysisOptions {
                lints,
                ..AnalysisOptions::default()
            });
            let after = text.replace("gold = 2", "");
            let introduced = gate_with_source(&db, "main.ink", &after, &[]);
            let codes: Vec<_> = introduced.iter().map(|d| (d.code, d.severity)).collect();
            codes
        };
        let warning = (DiagnosticCode::E014, Severity::Warning);
        assert_eq!(severity(LintPolicy::default()), [warning]);
        let denied = LintPolicy {
            deny_warnings: true,
            ..LintPolicy::default()
        };
        assert_eq!(severity(denied), [(DiagnosticCode::E014, Severity::Error)]);
    }
}
