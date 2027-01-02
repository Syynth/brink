//! Auto-fixes — `docs/autofix-spec.md` §7, on the worker.
//!
//! Every surface here is a caller of `brink_ide::fix::{fixes_for, collect,
//! fix_all}`; nothing reconstructs a fix. Three queries:
//!
//! - **fixes under the cursor** (the editor's code-action menu): every
//!   offered fix for the visible diagnostics whose own range covers the
//!   offset — "on the squiggle", the ruled narrowing.
//! - **offers** (the Problems panel): every offered fix in the compilation,
//!   paired with its diagnostic's `(path, range, code)` so each row looks
//!   itself up — ONE query per analysis, not one per row — plus the number
//!   the batch would take, for "Fix all safe (N)". The count is `collect`'s
//!   own length (the `admits` gate applied, identical fixes collapsed),
//!   never a tally of the offers: the button promises what pressing it does.
//! - **fix all** (§5's fixpoint), which answers each changed file's new text
//!   and changes nothing. The host owns the write: it applies each file
//!   through its own edit seam, so every editor over that file follows and
//!   undo sees the change.
//!
//! Two filters apply before a fix is ever offered, both matching what the
//! Problems panel shows (the intersection #3459 names): a suppressed
//! diagnostic (`// brink-disable`, `@[allow(…)]`) is dropped by
//! `apply_suppressions`, and a `[lints] "allow"`-levelled code — the one
//! `effective_severity` answers `None` for — is skipped, so no surface offers,
//! counts or applies a fix for a problem with no row.

use brink_db::LiveProject;
use brink_ide::OpenFile;
use brink_ide::fix::{Applicability, FixCx, FixPolicy, Select, collect, fixes_for, hidden_codes};
use brink_ir::FileId;

use crate::query::{Location, TextEdit};

/// `brink_ide::fix::Applicability`, as plain data.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Tier {
    Safe,
    Suggested,
    Placeholder,
}

impl Tier {
    fn of(tier: Applicability) -> Self {
        match tier {
            Applicability::Safe => Self::Safe,
            Applicability::Suggested => Self::Suggested,
            Applicability::Placeholder => Self::Placeholder,
        }
    }

    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Safe => "safe",
            Self::Suggested => "suggested",
            Self::Placeholder => "placeholder",
        }
    }
}

/// One offered fix, ready to apply: the edits are in bytes of each file as
/// it is now.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct FixPlan {
    pub code: String,
    pub title: String,
    pub tier: Tier,
    pub edits: Vec<TextEdit>,
    /// Placeholder fixes leave a hole the author fills; this is where.
    pub caret: Option<Location>,
}

/// A fix paired with the diagnostic it discharges — how a Problems row finds
/// its own without a query.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FixOffer {
    pub path: String,
    pub start: u32,
    pub end: u32,
    pub code: String,
    /// Whether the batch would take it — `FixPolicy::admits`, as opposed to
    /// `offers`, so a surface can tell "you may click this" from "Fix all
    /// will do this" without asking again.
    pub batchable: bool,
    pub fix: FixPlan,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FixOffers {
    pub offers: Vec<FixOffer>,
    /// The `N` in "Fix all safe (N)": what one batch round would take.
    pub batchable: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FixScope {
    Project,
    File(String),
}

/// What a fix-all pass did — and the text it would leave behind, for the
/// host to write.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FixAllReport {
    /// `(path, new source)` for every file whose text changed.
    pub files: Vec<(String, String)>,
    pub applied: usize,
    pub skipped_overlap: usize,
    pub remaining: usize,
    pub rounds: u8,
    pub cap_hit: bool,
}

/// The project's `[fix]` table as the fixers' policy — `brink-web`'s
/// `fix_policy` without the app ceiling (§6.2's setting is not in the native
/// studio yet).
fn policy(project: &LiveProject) -> FixPolicy {
    FixPolicy::of(project, None)
}

/// The safe fixes of the diagnostics that the Problems panel shows.
fn safe_fixes(project: &LiveProject) -> Select {
    let hidden = hidden_codes(&project.settings().options.lints);
    let read_only = crate::story::own_files(project).into_iter();
    let read_only = read_only.filter(|(path, _)| project.is_read_only(path));
    Select::all()
        .excluding_codes(hidden)
        .excluding_files(read_only.map(|(_, id)| id).collect())
        .with_tiers(vec![Applicability::Safe])
}

/// The batch selection: safe fixes only, over the compilation or one file.
fn batch_select(project: &LiveProject, scope: &FixScope) -> Option<Select> {
    let select = safe_fixes(project);
    Some(match scope {
        FixScope::Project => select,
        FixScope::File(path) => select.in_file(project.db().file_id(path)?),
    })
}

/// A file's diagnostics as the Problems panel shows them: suppressions
/// applied, `[lints] allow` codes dropped.
fn visible_diagnostics(project: &LiveProject, file: FileId) -> Vec<brink_ir::Diagnostic> {
    let db = project.db();
    let (Some(raw), Some(source)) = (db.diagnostics(file), db.source(file)) else {
        return Vec::new();
    };
    let unsuppressed = match db.suppressions(file) {
        Some(sup) => brink_ir::suppressions::apply_suppressions(file, source, raw.to_vec(), sup),
        None => raw.to_vec(),
    };
    let lints = &project.settings().options.lints;
    unsuppressed
        .into_iter()
        .filter(|d| brink_db::effective_severity(d.code, lints).is_some())
        .collect()
}

fn plan(project: &LiveProject, fix: brink_ide::fix::Fix) -> Option<FixPlan> {
    let db = project.db();
    let mut edits = Vec::with_capacity(fix.edits.len());
    for e in &fix.edits {
        // A fix in a file the author can't change is not applicable; a fix
        // that names a retired file is stale.
        let path = db.file_path(e.file)?;
        if project.is_read_only(path) {
            return None;
        }
        edits.push(TextEdit {
            path: path.to_owned(),
            start: e.range.start().into(),
            end: e.range.end().into(),
            new_text: e.new_text.clone(),
        });
    }
    let caret = match fix.caret {
        Some((file, at)) => Some(Location {
            path: db.file_path(file)?.to_owned(),
            start: at.into(),
            end: at.into(),
        }),
        None => None,
    };
    Some(FixPlan {
        code: fix.code.as_str().to_owned(),
        title: fix.title,
        tier: Tier::of(fix.applicability),
        edits,
        caret,
    })
}

/// Every fix for every visible diagnostic covering `offset` — the cursor
/// menu. `None` when the file is not in the session.
pub(crate) fn fixes_at(project: &LiveProject, path: &str, offset: u32) -> Option<Vec<FixPlan>> {
    let file = project.db().file_id(path)?;
    let source = project.db().source(file)?;
    let at = rowan::TextSize::from(crate::query::clamp_offset(source, offset));
    let policy = policy(project);
    let cx = FixCx::new(project.db());
    let mut seen: Vec<(String, String, Vec<TextEdit>)> = Vec::new();
    let mut out = Vec::new();
    for d in visible_diagnostics(project, file)
        .iter()
        .filter(|d| d.range.contains_inclusive(at))
    {
        for fix in fixes_for(&cx, d) {
            if !policy.offers(fix.code, fix.applicability) {
                continue;
            }
            let Some(plan) = plan(project, fix) else {
                continue;
            };
            // One site can carry several diagnostics of one code whose one
            // fix discharges them all; the menu shows that entry once.
            let key = (plan.code.clone(), plan.title.clone(), plan.edits.clone());
            if seen.contains(&key) {
                continue;
            }
            seen.push(key);
            out.push(plan);
        }
    }
    Some(out)
}

/// Every offered fix in the compilation, plus the batch count.
pub(crate) fn offers(project: &LiveProject) -> FixOffers {
    let policy = policy(project);
    let db = project.db();
    let cx = FixCx::new(db);
    let select = Select::all();
    let mut out = Vec::new();
    for file in select.files(db) {
        if project.db().is_library_file(file) {
            continue;
        }
        let Some(path) = db.file_path(file).map(str::to_owned) else {
            continue;
        };
        for d in &visible_diagnostics(project, file) {
            for fix in fixes_for(&cx, d) {
                if !policy.offers(fix.code, fix.applicability) {
                    continue;
                }
                let batchable = policy.admits(fix.code, fix.applicability);
                let Some(fix) = plan(project, fix) else {
                    continue;
                };
                out.push(FixOffer {
                    path: path.clone(),
                    start: d.range.start().into(),
                    end: d.range.end().into(),
                    code: d.code.as_str().to_owned(),
                    batchable,
                    fix,
                });
            }
        }
    }
    let batchable = collect(&cx, &safe_fixes(project), &policy).len();
    FixOffers {
        offers: out,
        batchable,
    }
}

/// Run the batch to its fixpoint and answer the text it produced. `None` when a file scope names a file the
/// session does not hold.
pub(crate) fn fix_all(project: &LiveProject, scope: &FixScope) -> Option<FixAllReport> {
    let select = batch_select(project, scope)?;
    let policy = policy(project);

    // Cheap bail before a whole-compilation pass whose answer is fixed:
    // sound because a fixer's per-instance tier never exceeds its declared
    // maximum.
    if !brink_ide::fix::FIXERS
        .iter()
        .any(|f| select.admits_tier(f.max_applicability()))
    {
        return Some(FixAllReport::default());
    }

    let max_rounds = brink_ide::fix::DEFAULT_MAX_ROUNDS;
    let report = brink_ide::fix::fix_all(project.db(), &select, &policy, max_rounds);
    Some(FixAllReport {
        files: report.files.into_iter().collect(),
        applied: report.applied.len(),
        skipped_overlap: report.skipped_overlap,
        remaining: report.remaining.len(),
        rounds: report.rounds,
        cap_hit: report.cap_hit,
    })
}

// ── Structural refactors (`brink_ide::code_actions`) ─────────────────

/// A whole-source refactor the editor offers beside the fixes: sort knots,
/// sort or format a knot's stitches, reorder a stitch. Carried as its
/// serialized `CodeActionData` so the resolve query needs no cursor.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Refactor {
    pub title: String,
    pub data: String,
}

/// The refactors at `offset`.
pub(crate) fn refactors(project: &LiveProject, path: &str, offset: u32) -> Option<Vec<Refactor>> {
    let file = OpenFile::at(project, path)?;
    let at = crate::query::clamp_offset(file.source(), offset) as usize;
    Some(
        brink_ide::code_actions::code_actions(file, at)
            .into_iter()
            .filter(|a| {
                // Only the whole-source ones. The moves rewrite the file
                // AND its references, so they need the gate a rename gets
                // — which the Binder's own Promote/Demote now go through
                // (`app/src/structural.rs`). This filter is belt and
                // braces rather than the reason they are absent: checked
                // 2026-09-07, `brink_ide::code_actions::code_actions`
                // never EMITS these three variants at all — nothing
                // constructs a `MoveStitch`/`PromoteStitch`/`DemoteKnot`
                // offer — so removing it changes nothing until the engine
                // starts offering them, at which point they must be
                // routed to the gated road rather than to
                // `ResolveRefactor`, which writes a new source with no
                // gate at all.
                !matches!(
                    a.data,
                    brink_ide::code_actions::CodeActionData::MoveStitch { .. }
                        | brink_ide::code_actions::CodeActionData::PromoteStitch { .. }
                        | brink_ide::code_actions::CodeActionData::DemoteKnot { .. }
                )
            })
            .filter_map(|a| {
                Some(Refactor {
                    title: a.title,
                    data: serde_json::to_string(&a.data).ok()?,
                })
            })
            .collect(),
    )
}

/// The file's new text after a refactor, or `None` when it changes nothing.
pub(crate) fn resolve_refactor(project: &LiveProject, path: &str, data: &str) -> Option<String> {
    let file = OpenFile::at(project, path)?;
    let data: brink_ide::code_actions::CodeActionData = serde_json::from_str(data).ok()?;
    brink_ide::code_actions::resolve_code_action(file, &data)
}
