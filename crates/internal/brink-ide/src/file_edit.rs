//! Edits that a tool wants to make to the project's files, and the text that
//! they give.

use std::cmp::Reverse;
use std::collections::BTreeMap;

use brink_db::ProjectDb;
use brink_ir::FileId;
use rowan::TextRange;

/// A single text edit within a file.
pub struct FileEdit {
    pub file: FileId,
    pub range: TextRange,
    pub new_text: String,
}

/// The new text of every file that `edits` change, by its path.
#[must_use]
pub fn edited_files<'a>(
    db: &ProjectDb,
    edits: impl IntoIterator<Item = &'a FileEdit>,
) -> BTreeMap<String, String> {
    let mut by_file: BTreeMap<FileId, Vec<&FileEdit>> = BTreeMap::new();
    for edit in edits {
        by_file.entry(edit.file).or_default().push(edit);
    }
    let edited = by_file.into_iter().filter_map(|(file, edits)| {
        let edits = edits.iter().map(|edit| (edit.range, &*edit.new_text));
        let text = edited_text(db.source(file)?, edits);
        Some((db.file_path(file)?.to_owned(), text))
    });
    edited.collect()
}

/// `source` with `edits` made. They may not overlap. One that isn't in `source`,
/// or that would split a character, is left out.
#[must_use]
pub fn edited_text<'a>(
    source: &str,
    edits: impl IntoIterator<Item = (TextRange, &'a str)>,
) -> String {
    let mut text = source.to_owned();
    let mut edits: Vec<_> = edits.into_iter().collect();
    // From the end, so that the ranges of the ones before stay right.
    edits.sort_by_key(|(range, _)| Reverse(range.start()));
    for (range, new_text) in edits {
        let range = std::ops::Range::<usize>::from(range);
        if text.get(range.clone()).is_some() {
            text.replace_range(range, new_text);
        }
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    fn edited(source: &str, edits: &[(u32, u32, &str)]) -> String {
        let range = |from: u32, to: u32| TextRange::new(from.into(), to.into());
        edited_text(
            source,
            edits.iter().map(|&(a, b, text)| (range(a, b), text)),
        )
    }

    #[test]
    fn edits_can_come_in_any_order() {
        let edits = [(11, 16, "G"), (0, 5, "ALPHABET")];
        assert_eq!(edited("alpha beta gamma", &edits), "ALPHABET beta G");
    }

    #[test]
    fn an_edit_that_does_not_fit_is_left_out() {
        assert_eq!(
            edited("caf\u{e9}", &[(0, 999, "x"), (4, 5, "y")]),
            "caf\u{e9}"
        );
    }
}
