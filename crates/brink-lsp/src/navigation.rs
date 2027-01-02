//! Answers about a file that come from every story that has it.

use std::collections::HashMap;
use std::path::Path;

use tower_lsp::lsp_types::{Location, Position, TextEdit, Url, WorkspaceEdit};

use crate::code_actions::workspace_edit;
use crate::story::Snapshot;

/// Every place that uses what is at a place in a file. `None` if a story changed
/// before there was an answer.
pub fn references(
    stories: Vec<Snapshot>,
    path: &Path,
    position: Position,
    with_declaration: bool,
) -> Option<Vec<Location>> {
    let mut places: Vec<Location> = Vec::new();
    for story in stories {
        story.ask(|story| {
            let Some(file) = story.at(path) else {
                return;
            };
            let found = brink_ide::navigation::find_references(
                story.db(),
                story.db().names(),
                file.id,
                file.offset(position),
                with_declaration,
            );
            for place in found {
                let place = story.location(place.file, place.range);
                places.extend(place.filter(|place| !places.contains(place)));
            }
        })?;
    }
    Some(places)
}

/// The edits that rename what is at a place in a file, in every story that has
/// the file. The inner `None` if they can't all be made, the outer one if a story
/// changed before there was an answer.
#[expect(clippy::option_option, reason = "like every answer from a snapshot")]
pub fn rename(
    stories: Vec<Snapshot>,
    path: &Path,
    position: Position,
    new_name: &str,
) -> Option<Option<WorkspaceEdit>> {
    let mut all: HashMap<Url, Vec<TextEdit>> = HashMap::new();
    for story in stories {
        let edit = story.ask(|story| {
            let Some(file) = story.at(path) else {
                return Some(WorkspaceEdit::default());
            };
            let (db, offset) = (story.db(), file.offset(position));
            match brink_ide::rename::rename(db, db.names(), file.id, offset, new_name) {
                Some(renamed) => workspace_edit(story, &renamed.edits),
                None => Some(WorkspaceEdit::default()),
            }
        })?;
        let Some(edit) = edit else {
            return Some(None);
        };
        for (url, edits) in edit.changes.into_iter().flatten() {
            let known = all.entry(url).or_default();
            for edit in edits {
                if !known.contains(&edit) {
                    known.push(edit);
                }
            }
        }
    }
    Some((!all.is_empty()).then(|| WorkspaceEdit {
        changes: Some(all),
        ..WorkspaceEdit::default()
    }))
}
