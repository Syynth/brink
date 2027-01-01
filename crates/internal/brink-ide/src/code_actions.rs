use brink_db::Language;
use brink_ir::source_tools::Level;
use rowan::TextSize;

use crate::declarations::{Declared, OpenFile};
use crate::formatting::{Formatted, format_region};
use crate::language::noun;
use crate::structural_move;
use crate::structural_result::StructuralResult;

/// The kind of code action.
pub enum CodeActionKind {
    QuickFix,
    Refactor,
    Source,
}

/// Data identifying which code action to perform on resolve.
///
/// **Structural refactors only** (`docs/autofix-spec.md` §2, #3377): a
/// diagnostic-keyed fix is not a `CodeActionData` — it travels as a
/// [`Fix`](crate::fix::Fix) carrying its own `Vec<FileEdit>`, and
/// [`resolve_code_action`]'s whole-source return stays for the refactors
/// below.
///
/// Serializes to a self-describing, internally-tagged JSON object (the `action`
/// field is the discriminator). This is the payload carried in a code action's
/// `data` field over the wasm boundary so a selected action can be passed back
/// to `resolve_code_action` without re-deriving it from the cursor position.
#[derive(Debug, serde::Serialize, serde::Deserialize)]
#[serde(tag = "action")]
pub enum CodeActionData {
    SortKnots,
    SortStitches {
        knot: String,
    },
    FormatKnot {
        knot: String,
    },
    FormatStitch {
        knot: String,
        stitch: String,
    },
    ReorderStitch {
        knot: String,
        stitch: String,
        direction: structural_move::Direction,
    },
    MoveStitch {
        src_knot: String,
        stitch: String,
        dest_knot: String,
    },
    PromoteStitch {
        knot: String,
        stitch: String,
    },
    DemoteKnot {
        knot: String,
        dest_knot: String,
    },
}

/// A code action offered to the user.
pub struct CodeAction {
    pub title: String,
    pub kind: CodeActionKind,
    pub data: CodeActionData,
}

/// Collect all applicable code actions for a file and a byte offset in it.
#[must_use]
pub fn code_actions(file: OpenFile<'_>, offset: usize) -> Vec<CodeAction> {
    let language = Language::of(file.path());
    let knots = file.knots();
    let mut actions = Vec::new();
    let mut offer = |title, data| {
        actions.push(CodeAction {
            title,
            kind: CodeActionKind::Source,
            data,
        });
    };

    if !structural_move::is_sorted(&knots) {
        let what = noun(language, Level::Top, false);
        offer(
            format!("Sort {what}s alphabetically"),
            CodeActionData::SortKnots,
        );
    }

    let offset = TextSize::try_from(offset).unwrap_or(TextSize::of(file.source()));
    let Some(knot) = at(&knots, offset) else {
        return actions;
    };
    let formatted = Formatted::new(file);
    let changes = |stitch| {
        formatted
            .as_ref()
            .and_then(|formatted| formatted.region(&knots, knot.name, stitch))
            .is_some_and(|text| text != file.source())
    };

    if changes(None) {
        let what = noun(language, Level::Top, knot.is_function);
        offer(
            format!("Format {what} '{}'", knot.name),
            CodeActionData::FormatKnot {
                knot: knot.name.to_owned(),
            },
        );
    }
    if !structural_move::is_sorted(&knot.stitches) {
        let what = match language {
            Language::Ink => "stitches",
            Language::Native => "nested flows",
        };
        offer(
            format!("Sort {what} in '{}' alphabetically", knot.name),
            CodeActionData::SortStitches {
                knot: knot.name.to_owned(),
            },
        );
    }
    if let Some(stitch) = at(&knot.stitches, offset)
        && changes(Some(stitch.name))
    {
        let what = noun(language, Level::Nested, false);
        offer(
            format!("Format {what} '{}'", stitch.name),
            CodeActionData::FormatStitch {
                knot: knot.name.to_owned(),
                stitch: stitch.name.to_owned(),
            },
        );
    }

    actions
}

/// The one that has `offset` in it, or else the one that ends there.
fn at<'d, 'a>(items: &'d [Declared<'a>], offset: TextSize) -> Option<&'d Declared<'a>> {
    items
        .iter()
        .find(|it| it.contains(offset))
        .or_else(|| items.iter().rfind(|it| it.range.end() == offset))
}

/// The file's new text after a code action, or `None` if that is the same.
///
/// For the structural moves, which can change other files too, use
/// [`resolve_structural_action`].
#[must_use]
pub fn resolve_code_action(file: OpenFile<'_>, data: &CodeActionData) -> Option<String> {
    let new_source = match data {
        CodeActionData::SortKnots => structural_move::sort_knots(file),
        CodeActionData::SortStitches { knot } => structural_move::sort_stitches(file, knot),
        CodeActionData::FormatKnot { knot } => format_region(file, knot, None),
        CodeActionData::FormatStitch { knot, stitch } => format_region(file, knot, Some(stitch)),
        CodeActionData::ReorderStitch {
            knot,
            stitch,
            direction,
        } => structural_move::reorder_stitch(file, knot, stitch, *direction).ok()?,
        CodeActionData::MoveStitch { .. }
        | CodeActionData::PromoteStitch { .. }
        | CodeActionData::DemoteKnot { .. } => return None,
    };
    (new_source != file.source()).then_some(new_source)
}

/// The result of a structural move, which the caller still has to check for what
/// it breaks. `None` for the other actions.
#[must_use]
pub fn resolve_structural_action(
    file: OpenFile<'_>,
    data: &CodeActionData,
) -> Option<StructuralResult> {
    match data {
        CodeActionData::MoveStitch {
            src_knot,
            stitch,
            dest_knot,
        } => structural_move::move_stitch(file, src_knot, stitch, dest_knot).ok(),
        CodeActionData::PromoteStitch { knot, stitch } => {
            structural_move::promote_stitch_to_knot(file, knot, stitch).ok()
        }
        CodeActionData::DemoteKnot { knot, dest_knot } => {
            structural_move::demote_knot_to_stitch(file, knot, dest_knot).ok()
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::IdeSession;

    fn titles(path: &str, source: &str, at: &str) -> Vec<String> {
        let mut session = IdeSession::new();
        session.update_and_analyze(path, source.to_owned());
        let file = session.open_file(path).unwrap();
        code_actions(file, source.find(at).unwrap())
            .into_iter()
            .map(|action| {
                let text = resolve_code_action(file, &action.data);
                assert!(text.is_some(), "'{}' changes nothing", action.title);
                action.title
            })
            .collect()
    }

    #[test]
    fn both_languages_offer_the_same() {
        let source = "=== b ===\nB.\n= z\n   Z.\n-> DONE\n= y\n-> DONE\n=== a ===\nA.\n-> DONE\n";
        assert_eq!(
            titles("main.ink", source, "Z."),
            [
                "Sort knots alphabetically",
                "Format knot 'b'",
                "Sort stitches in 'b' alphabetically",
                "Format stitch 'z'",
            ]
        );
        let source = "\
flow b() {
    flow z() {
      Z.
    }

    flow y() {
        Y.
    }
}

fn a() {
  let x = 1;
}
";
        assert_eq!(
            titles("main.brink", source, "Z."),
            [
                "Sort flows alphabetically",
                "Format flow 'b'",
                "Sort nested flows in 'b' alphabetically",
                "Format nested flow 'z'",
            ]
        );
        assert_eq!(
            titles("main.brink", source, "let"),
            ["Sort flows alphabetically", "Format function 'a'"]
        );
        assert!(!titles("main.brink", source, "Y.").contains(&"Format nested flow 'y'".to_owned()));
    }

    #[test]
    fn formatting_one_flow_leaves_the_rest() {
        let source = "flow a() {\n  A.\n}\n\nflow b() {\n  B.\n}\n";
        let mut session = IdeSession::new();
        session.update_and_analyze("main.brink", source.to_owned());
        let file = session.open_file("main.brink").unwrap();
        assert_eq!(
            format_region(file, "b", None),
            "flow a() {\n  A.\n}\n\nflow b() {\n    B.\n}\n"
        );
    }
}
