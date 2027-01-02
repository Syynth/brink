//! Fixes and refactors, as the client's code actions.

use std::collections::{BTreeMap, HashMap};

use brink_ide::code_actions::CodeActionData;
use brink_ide::fix::Select;
use tower_lsp::lsp_types::{
    CodeAction, CodeActionKind, CodeActionOrCommand, TextEdit, WorkspaceEdit,
};

use crate::convert::{self, LineIndex};
use crate::story::{Story, StoryFile};

/// The `source.fixAll.brink` kind — VS Code's fix-on-save `codeAction`
/// request names exactly this in `context.only` (`docs/autofix-spec.md` §7).
/// A `const`, not a `static`: [`CodeActionKind`] is `Clone`-only (its inner
/// `Cow` is not `Copy`), and a `const` re-embeds a fresh value at every use
/// site, so every reference below owns its own copy without an explicit
/// `.clone()`.
pub(crate) const FIX_ALL_BRINK_KIND: CodeActionKind = CodeActionKind::new("source.fixAll.brink");

/// Whether a `codeAction` request's `context.only` filter reaches `kind` —
/// LSP's kind hierarchy is dot-separated, so a request for a shared prefix
/// (the built-in `"source"` or `"source.fixAll"`) also reaches our
/// namespaced [`FIX_ALL_BRINK_KIND`]. `None` (no filter at all) never
/// matches: this gates [`fix_all_action`], the expensive whole-compilation
/// pass, and a routine lightbulb-menu request (`only: None`) should not pay
/// for it — only an explicit ask (fix-on-save, "Fix all" from the palette)
/// does.
pub(crate) fn wants_kind(only: Option<&[CodeActionKind]>, kind: &str) -> bool {
    only.is_some_and(|kinds| {
        kinds.iter().any(|k| {
            let k = k.as_str();
            kind == k
                || kind
                    .strip_prefix(k)
                    .is_some_and(|rest| rest.starts_with('.'))
        })
    })
}

/// What makes two offered fixes the same quick-fix menu entry — mirrors
/// [`brink_ide::fix`]'s own (private) dedup key exactly. [`fix_code_actions`]
/// inlines that fixer-dispatch loop rather than calling the crate's
/// [`brink_ide::fix::fixes_at`] pull, because this needs the *diagnostic*
/// each collapsed fix came from (to populate `CodeAction.diagnostics`, §7)
/// and `fixes_at` returns only the collapsed `Fix`es.
type FixIdentity = (&'static str, String, Vec<(u32, u32, u32, String)>);

fn fix_identity(fix: &brink_ide::fix::Fix) -> FixIdentity {
    (
        fix.code.as_str(),
        fix.title.clone(),
        fix.edits
            .iter()
            .map(|e| {
                (
                    e.file.0,
                    u32::from(e.range.start()),
                    u32::from(e.range.end()),
                    e.new_text.clone(),
                )
            })
            .collect(),
    )
}

/// Convert a `CodeActionData` variant to JSON for LSP code action data.
pub(crate) fn code_action_data_to_json(data: &CodeActionData, uri: &str) -> serde_json::Value {
    match data {
        CodeActionData::SortKnots => {
            serde_json::json!({ "kind": "sort_knots", "uri": uri })
        }
        CodeActionData::SortStitches { knot } => {
            serde_json::json!({ "kind": "sort_stitches", "uri": uri, "knot": knot })
        }
        CodeActionData::FormatKnot { knot } => {
            serde_json::json!({ "kind": "format_knot", "uri": uri, "knot": knot })
        }
        CodeActionData::FormatStitch { knot, stitch } => {
            serde_json::json!({ "kind": "format_stitch", "uri": uri, "knot": knot, "stitch": stitch })
        }
        // Structural move actions — not yet wired in LSP resolve.
        // Surfaced as code actions so editors show them; resolve is a no-op
        // until the LSP gains workspace/applyEdit support for these.
        CodeActionData::ReorderStitch {
            knot,
            stitch,
            direction,
        } => {
            let dir = match direction {
                brink_ide::structural_move::Direction::Up => -1,
                brink_ide::structural_move::Direction::Down => 1,
            };
            serde_json::json!({
                "kind": "reorder_stitch", "uri": uri,
                "knot": knot, "stitch": stitch, "direction": dir,
            })
        }
        CodeActionData::MoveStitch {
            src_knot,
            stitch,
            dest_knot,
        } => serde_json::json!({
            "kind": "move_stitch", "uri": uri,
            "src_knot": src_knot, "stitch": stitch, "dest_knot": dest_knot,
        }),
        CodeActionData::PromoteStitch { knot, stitch } => {
            serde_json::json!({
                "kind": "promote_stitch", "uri": uri, "knot": knot, "stitch": stitch,
            })
        }
        CodeActionData::DemoteKnot { knot, dest_knot } => {
            serde_json::json!({
                "kind": "demote_knot", "uri": uri, "knot": knot, "dest_knot": dest_knot,
            })
        }
    }
}

/// What [`code_action_data_to_json`] wrote. `None` for the actions on stitches
/// and knots that can't be resolved yet: reorder, move, promote and demote.
pub(crate) fn code_action_data_from_json(
    kind: Option<&str>,
    data: &serde_json::Value,
) -> Option<CodeActionData> {
    let knot_name = data
        .get("knot")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default();

    Some(match kind {
        Some("sort_knots") => CodeActionData::SortKnots,
        Some("sort_stitches") => CodeActionData::SortStitches {
            knot: knot_name.to_owned(),
        },
        Some("format_knot") => CodeActionData::FormatKnot {
            knot: knot_name.to_owned(),
        },
        Some("format_stitch") => {
            let stitch_name = data
                .get("stitch")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            CodeActionData::FormatStitch {
                knot: knot_name.to_owned(),
                stitch: stitch_name.to_owned(),
            }
        }
        _ => return None,
    })
}

/// The diagnostic-keyed auto-fixes offered at `offset`, as LSP quick-fix
/// code actions (`docs/autofix-spec.md` §7).
///
/// A [`Fix`](brink_ide::fix::Fix) carries its own edits, so the
/// `WorkspaceEdit` is built here and the action needs no
/// `code_action_resolve` round-trip. Each action also carries the diagnostic it
/// discharges.
pub(crate) fn fix_code_actions(
    file: &StoryFile<'_>,
    offset: rowan::TextSize,
) -> Vec<CodeActionOrCommand> {
    let story = file.story;
    let policy = story.fix_policy();
    let cx = brink_ide::fix::FixCx::new(story.db());
    let mut seen: Vec<FixIdentity> = Vec::new();
    let mut actions = Vec::new();
    for problem in story.live.diagnostics(file.key()) {
        if !problem.diagnostic.range.contains_inclusive(offset) {
            continue;
        }
        for fix in brink_ide::fix::fixes_for(&cx, &problem.diagnostic) {
            let identity = fix_identity(&fix);
            if !policy.offers(fix.code, fix.applicability) || seen.contains(&identity) {
                continue;
            }
            seen.push(identity);
            let Some(edit) = workspace_edit(story, &fix.edits) else {
                continue;
            };
            actions.push(CodeActionOrCommand::CodeAction(CodeAction {
                title: fix.title,
                kind: Some(CodeActionKind::QUICKFIX),
                diagnostics: Some(vec![convert::problem_to_lsp(&problem, &file.lines)]),
                edit: Some(edit),
                ..Default::default()
            }));
        }
    }
    actions
}

/// Some edits as one the client can make. `None` if it can't make all of them.
pub(crate) fn workspace_edit(
    story: Story<'_>,
    edits: &[brink_ide::rename::FileEdit],
) -> Option<WorkspaceEdit> {
    let mut changes: HashMap<_, Vec<TextEdit>> = HashMap::new();
    for edit in edits {
        let place = story.location(edit.file, edit.range)?;
        changes.entry(place.uri).or_default().push(TextEdit {
            range: place.range,
            new_text: edit.new_text.clone(),
        });
    }
    (!changes.is_empty()).then(|| WorkspaceEdit {
        changes: Some(changes),
        ..Default::default()
    })
}

/// Every fix that can be made without asking, in one edit that replaces the whole
/// text of each changed file (`docs/autofix-spec.md` §7).
///
/// It runs on a [copy](brink_ide::session::IdeSession::copy_of) of the story,
/// because clients ask for code actions all the time, and may never make the
/// edit.
pub(crate) fn fix_all_action(story: Story<'_>) -> Option<CodeActionOrCommand> {
    let select = Select::all().excluding_codes(brink_ide::fix::hidden_codes(story.lints()));
    Some(CodeActionOrCommand::CodeAction(CodeAction {
        title: "Fix all auto-fixable problems".to_owned(),
        kind: Some(FIX_ALL_BRINK_KIND),
        edit: Some(fix_all_edit(story, &select)?),
        ..Default::default()
    }))
}

/// The edit that makes all of the `select`ed fixes that the project makes by
/// itself. `None` if there are none, or a file that changes isn't on disk: half
/// of the changes would be worse than none.
pub(crate) fn fix_all_edit(story: Story<'_>, select: &Select) -> Option<WorkspaceEdit> {
    let db = story.db();
    let mut scratch = brink_ide::session::IdeSession::copy_of(db);
    let report = brink_ide::fix::fix_all(
        &mut scratch,
        select,
        &story.fix_policy(),
        brink_ide::fix::DEFAULT_MAX_ROUNDS,
    );
    if report.applied.is_empty() {
        return None;
    }

    let originals: BTreeMap<&str, brink_ir::FileId> = (db.file_ids())
        .filter_map(|id| Some((db.file_path(id)?, id)))
        .collect();
    let mut changes = HashMap::new();
    for (key, id) in originals {
        let original = db.source(id)?;
        let fixed = scratch.db().file_id(key);
        let Some(fixed) = fixed.and_then(|id| scratch.db().source(id)) else {
            continue;
        };
        if fixed == original {
            continue;
        }
        let whole = rowan::TextRange::up_to(rowan::TextSize::of(original));
        let edit = TextEdit {
            range: convert::to_lsp_range(whole, &LineIndex::new(original)),
            new_text: fixed.to_owned(),
        };
        changes.insert(story.url(id)?, vec![edit]);
    }
    (!changes.is_empty()).then(|| WorkspaceEdit {
        changes: Some(changes),
        ..Default::default()
    })
}
