//! Whole-file rename / move with `INCLUDE`-reference rewriting (#164 Stage 3).
//!
//! [`rename_file`] rewrites the `INCLUDE`s that name the file, and if the move
//! changes the folder that a story's `INCLUDE` paths start at, those too (see
//! [`crate::include_moves`]). The edits in the moved file are folded into
//! `new_source`, the others are `cross_file_edits` (the wasm layer resolves
//! each to a full file source). The op runs the op-agnostic breakage gate
//! (#316) on the project as it is after the move.

use std::collections::BTreeMap;

use crate::include_moves::move_edits;
use crate::session::IdeSession;
use crate::structural_result::StructuralResult;

/// Errors from a file rename/move.
#[derive(Debug, thiserror::Error)]
pub enum RenameError {
    #[error("file '{0}' not found")]
    NotFound(String),
    #[error("a file already exists at '{0}'")]
    DestinationExists(String),
}

/// Rename (or move) the file at `old` to `new`, rewriting every `INCLUDE` that
/// the move changes the path of.
///
/// # Errors
/// [`RenameError::NotFound`] if `old` is not loaded; [`RenameError::DestinationExists`]
/// if a different file already occupies `new`.
pub fn rename_file(
    session: &IdeSession,
    old: &str,
    new: &str,
) -> Result<StructuralResult, RenameError> {
    let old_id = session
        .file_id(old)
        .ok_or_else(|| RenameError::NotFound(old.to_owned()))?;
    let old_source = session
        .source(old_id)
        .ok_or_else(|| RenameError::NotFound(old.to_owned()))?;

    if old == new {
        // No-op: the file keeps its content and no includes change.
        return Ok(StructuralResult::safe_source(old_source.to_owned()));
    }
    if session.file_id(new).is_some() {
        return Err(RenameError::DestinationExists(new.to_owned()));
    }

    let moved = BTreeMap::from([(old.to_owned(), new.to_owned())]);
    let mut edits = move_edits(session, &moved);
    Ok(StructuralResult {
        new_source: edits.moved_sources.remove(old),
        cross_file_edits: edits.cross_file_edits,
        safe: edits.introduced.is_empty(),
        introduced: edits.introduced,
    })
}

#[cfg(test)]
mod tests {
    use super::rename_file;
    use crate::session::IdeSession;

    fn session(files: &[(&str, &str)]) -> IdeSession {
        let mut s = IdeSession::new();
        for (path, src) in files {
            s.update_and_analyze(path, (*src).to_owned());
        }
        s
    }

    /// The rewritten primary-file source of a structural result (`unwrap`ped).
    fn ns(result: &crate::structural_result::StructuralResult) -> &str {
        result.new_source.as_deref().expect("new_source")
    }

    #[test]
    fn rename_in_place_rewrites_inbound_filename() {
        let s = session(&[
            ("main.ink", "INCLUDE lib.ink\n-> END\n"),
            ("lib.ink", "=== helper ===\n-> END\n"),
        ]);
        let result = rename_file(&s, "lib.ink", "util.ink").unwrap();
        // No outbound includes — the moved file's content is untouched.
        assert_eq!(ns(&result), "=== helper ===\n-> END\n");
        // main.ink's INCLUDE token is re-pointed at the new bare name.
        assert_eq!(result.cross_file_edits.len(), 1);
        assert_eq!(result.cross_file_edits[0].new_text, "util.ink");
    }

    #[test]
    fn move_into_subdir_rewrites_only_the_includes_of_it() {
        let intro = "INCLUDE lib.ink\n=== intro ===\n-> END\n";
        let s = session(&[
            ("main.ink", "INCLUDE intro.ink\n-> END\n"),
            ("intro.ink", intro),
            ("lib.ink", "=== helper ===\n-> END\n"),
        ]);
        let result = rename_file(&s, "intro.ink", "scenes/intro.ink").unwrap();
        // Its own paths start at main.ink's folder (#3837), before and after.
        assert_eq!(ns(&result), intro);
        assert!(result.safe, "{:?}", result.introduced);
        assert_eq!(result.cross_file_edits.len(), 1);
        assert_eq!(result.cross_file_edits[0].new_text, "scenes/intro.ink");
    }

    #[test]
    fn moving_the_main_file_rewrites_every_path_in_its_story() {
        let s = session(&[
            ("main.ink", "INCLUDE scenes/a.ink\n-> a\n"),
            ("scenes/a.ink", "INCLUDE scenes/b.ink\n=== a ===\n-> b\n"),
            ("scenes/b.ink", "=== b ===\n-> END\n"),
            ("other.ink", "INCLUDE lib.ink\n-> END\n"),
            ("lib.ink", "VAR x = 1\n"),
        ]);
        let result = rename_file(&s, "main.ink", "scenes/main.ink").unwrap();
        assert_eq!(ns(&result), "INCLUDE a.ink\n-> a\n");
        let edits: Vec<_> = result
            .cross_file_edits
            .iter()
            .map(|edit| (s.file_path(edit.file).unwrap(), &*edit.new_text))
            .collect();
        assert_eq!(edits, [("scenes/a.ink", "b.ink")]);
        assert!(result.safe, "{:?}", result.introduced);
    }

    /// Which of two main files the shared file's paths go by can change with
    /// a move. The paths follow it.
    #[test]
    fn a_shared_files_paths_follow_its_main_file() {
        let mut s = session(&[
            ("a/main.ink", "INCLUDE ../lib/one.ink\n-> END\n"),
            ("b/deep/main.ink", "INCLUDE ../../lib/one.ink\n-> END\n"),
            ("lib/one.ink", "INCLUDE ../lib/two.ink\n"),
            ("lib/two.ink", "VAR x = 1\n"),
        ]);
        let edits = |s: &IdeSession| -> Vec<String> {
            let result = rename_file(s, "a/main.ink", "c/main.ink").unwrap();
            let edits = result.cross_file_edits.into_iter();
            edits.map(|edit| edit.new_text).collect()
        };
        assert_eq!(edits(&s), ["../../lib/two.ink"], "b/deep/main.ink is first");
        let options = s.analysis_options();
        s.compile("a/main.ink", &options).unwrap();
        assert_eq!(edits(&s), Vec::<String>::new(), "a/main.ink is the entry");
    }

    #[test]
    fn move_shallower_rewrites_outbound_to_bare_names() {
        // Regression (#318): moving a file UP a directory (chapters/main.ink →
        // main.ink) must rewrite its own relative includes from `../host.ink`
        // to the bare `host.ink`, not leave them pointing at the old dir.
        let s = session(&[
            (
                "chapters/main.ink",
                "INCLUDE ../host.ink\nINCLUDE ../phone.ink\n-> END\n",
            ),
            ("host.ink", "=== host ===\n-> END\n"),
            ("phone.ink", "=== phone ===\n-> END\n"),
        ]);
        let result = rename_file(&s, "chapters/main.ink", "main.ink").unwrap();
        assert!(
            ns(&result).contains("INCLUDE host.ink"),
            "host include not rewritten to bare name: {}",
            ns(&result)
        );
        assert!(
            ns(&result).contains("INCLUDE phone.ink"),
            "phone include not rewritten to bare name: {}",
            ns(&result)
        );
        assert!(
            !ns(&result).contains("chapters/host.ink"),
            "stale chapters/ prefix leaked: {}",
            ns(&result)
        );
        assert!(
            !ns(&result).contains("../host.ink"),
            "stale ../ prefix leaked: {}",
            ns(&result)
        );
    }

    #[test]
    fn move_deeper_then_shallower_round_trips_outbound() {
        // Regression (#318): a deeper move followed by the inverse shallower
        // move restores the original include text exactly.
        let original = "INCLUDE lib.ink\n=== intro ===\n-> END\n";
        let s = session(&[
            ("intro.ink", original),
            ("lib.ink", "=== helper ===\n-> END\n"),
        ]);

        // Deeper: intro.ink → scenes/intro.ink, so `lib.ink` → `../lib.ink`.
        let deeper = rename_file(&s, "intro.ink", "scenes/intro.ink").unwrap();
        assert!(
            ns(&deeper).contains("INCLUDE ../lib.ink"),
            "deeper move did not rewrite outbound: {}",
            ns(&deeper)
        );

        // Rebuild the session as if the deeper move had been applied, then move
        // back to the root.
        let deeper_source = ns(&deeper).to_owned();
        let s2 = session(&[
            ("scenes/intro.ink", &deeper_source),
            ("lib.ink", "=== helper ===\n-> END\n"),
        ]);
        let shallower = rename_file(&s2, "scenes/intro.ink", "intro.ink").unwrap();
        assert_eq!(
            ns(&shallower),
            original,
            "round-trip did not restore original include text",
        );
    }

    /// A `.brink` file's module is its path, so a new name leaves the `use`s of
    /// it with nothing to find. The gate has to say so.
    #[test]
    fn renaming_a_used_brink_file_is_not_safe() {
        let main = "use story::lib::k;\n\nflow main() {\n  -> k\n}\n";
        let s = session(&[
            ("lib.brink", "pub flow k() {\n  Hi.\n}\n"),
            ("main.brink", main),
        ]);
        let before = &s.analysis().unwrap().diagnostics;
        assert!(before.is_empty(), "{before:?}");
        let result = rename_file(&s, "lib.brink", "other.brink").unwrap();
        assert!(!result.safe);
        let codes: Vec<_> = result.introduced.iter().map(|d| d.code.as_str()).collect();
        assert_eq!(codes, ["E025"], "{:?}", result.introduced);
    }

    #[test]
    fn rename_noop_when_old_equals_new() {
        let s = session(&[("a.ink", "INCLUDE b.ink\n-> END\n"), ("b.ink", "-> END\n")]);
        let r = rename_file(&s, "a.ink", "a.ink").unwrap();
        assert!(r.cross_file_edits.is_empty());
        assert_eq!(ns(&r), "INCLUDE b.ink\n-> END\n");
    }

    #[test]
    fn rename_errors_when_destination_exists() {
        let s = session(&[("a.ink", "-> END\n"), ("b.ink", "-> END\n")]);
        assert!(rename_file(&s, "a.ink", "b.ink").is_err());
    }

    #[test]
    fn rename_errors_when_source_missing() {
        let s = session(&[("a.ink", "-> END\n")]);
        assert!(rename_file(&s, "ghost.ink", "x.ink").is_err());
    }
}
