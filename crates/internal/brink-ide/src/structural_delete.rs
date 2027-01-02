//! Delete a knot or stitch, or a flow or function, and report what that breaks
//! (#316).
//!
//! Its docs go with it, and so do its stitches. What still goes to it then has
//! nowhere to go, and those problems come back with the result, so that the
//! studio can show them before anything is deleted.

use rowan::TextRange;

use crate::declarations::{OpenFile, find};
use crate::structural_move::{MoveError, find_stitch};
use crate::structural_result::{StructuralResult, gate_with_source};

/// Delete a knot (`stitch` = `None`) or a stitch within a knot. Nothing is
/// changed yet.
///
/// # Errors
/// [`MoveError::SourceNotFound`] if the knot doesn't exist;
/// [`MoveError::StitchNotFound`] if the named stitch doesn't exist in it;
/// [`MoveError::Unmovable`] if what it owns isn't clear.
pub fn delete_symbol(
    file: OpenFile<'_>,
    knot: &str,
    stitch: Option<&str>,
) -> Result<StructuralResult, MoveError> {
    let knots = file.knots();
    let knot = find(&knots, knot).ok_or(MoveError::SourceNotFound)?;
    let item = match stitch {
        None => knot,
        Some(stitch) => find_stitch(knot, stitch)?,
    };
    let cut: TextRange = item
        .region
        .ok_or_else(|| MoveError::Unmovable {
            name: item.name.to_owned(),
        })?
        .cut;
    let mut new_source = file.source().to_owned();
    new_source.replace_range(std::ops::Range::<usize>::from(cut), "");

    let introduced = gate_with_source(file.db, file.path(), &new_source, &[]);
    Ok(StructuralResult {
        new_source: Some(new_source),
        cross_file_edits: Vec::new(),
        safe: introduced.is_empty(),
        introduced,
    })
}

#[cfg(test)]
mod tests {
    use super::delete_symbol;
    use brink_db::ProjectDb;

    fn session(files: &[(&str, &str)]) -> ProjectDb {
        let mut s = ProjectDb::new();
        for (path, src) in files {
            s.set_file(path, (*src).to_owned());
        }
        s
    }

    #[test]
    fn delete_unreferenced_knot_is_safe() {
        let s = session(&[("main.ink", "=== a ===\n-> END\n=== b ===\n-> END\n")]);
        let r = delete_symbol(
            crate::OpenFile::of(&s, "main.ink").expect("there"),
            "b",
            None,
        )
        .unwrap();
        let out = r.new_source.as_deref().unwrap();
        assert!(!out.contains("=== b ==="), "b removed: {out}");
        assert!(out.contains("=== a ==="), "a kept: {out}");
        assert!(
            r.safe,
            "no references, so no breakage: {:?}",
            introduced(&r)
        );
        assert!(r.introduced.is_empty());
    }

    #[test]
    fn delete_referenced_knot_reports_dangling_refs() {
        // `start` diverts to `target`; deleting `target` makes that divert dangle.
        let s = session(&[(
            "main.ink",
            "=== start ===\n-> target\n=== target ===\n-> END\n",
        )]);
        let r = delete_symbol(
            crate::OpenFile::of(&s, "main.ink").expect("there"),
            "target",
            None,
        )
        .unwrap();
        assert!(!r.safe, "deleting a referenced knot is not safe");
        assert!(
            !r.introduced.is_empty(),
            "the dangling divert is reported: {:?}",
            introduced(&r)
        );
    }

    #[test]
    fn delete_referenced_knot_reports_cross_file_dangle() {
        let s = session(&[
            ("main.ink", "INCLUDE lib.ink\n-> helper\n-> END\n"),
            ("lib.ink", "=== helper ===\n-> END\n"),
        ]);
        let r = delete_symbol(
            crate::OpenFile::of(&s, "lib.ink").expect("there"),
            "helper",
            None,
        )
        .unwrap();
        assert!(!r.safe, "a cross-file reference still dangles");
        assert!(
            !r.introduced.is_empty(),
            "cross-file dangle reported: {:?}",
            introduced(&r)
        );
    }

    #[test]
    fn delete_stitch_keeps_siblings() {
        let s = session(&[(
            "main.ink",
            "=== k ===\n= alpha\nA.\n= beta\nB.\n= gamma\nG.\n",
        )]);
        let r = delete_symbol(
            crate::OpenFile::of(&s, "main.ink").expect("there"),
            "k",
            Some("beta"),
        )
        .unwrap();
        let out = r.new_source.as_deref().unwrap();
        assert!(!out.contains("= beta"), "beta removed: {out}");
        assert!(out.contains("= alpha") && out.contains("= gamma"), "{out}");
    }

    #[test]
    fn delete_knot_removes_nested_stitches() {
        let s = session(&[(
            "main.ink",
            "=== outer ===\nIntro.\n= inner\nNested.\n=== other ===\n-> END\n",
        )]);
        let r = delete_symbol(
            crate::OpenFile::of(&s, "main.ink").expect("there"),
            "outer",
            None,
        )
        .unwrap();
        let out = r.new_source.as_deref().unwrap();
        assert!(!out.contains("=== outer ==="), "knot removed: {out}");
        assert!(!out.contains("= inner"), "nested stitch removed too: {out}");
        assert!(out.contains("=== other ==="), "neighbor kept: {out}");
    }

    #[test]
    fn delete_unknown_symbol_errors() {
        let s = session(&[("main.ink", "=== a ===\n-> END\n")]);
        assert!(
            delete_symbol(
                crate::OpenFile::of(&s, "main.ink").expect("there"),
                "ghost",
                None
            )
            .is_err()
        );
        assert!(
            delete_symbol(
                crate::OpenFile::of(&s, "main.ink").expect("there"),
                "a",
                Some("ghost")
            )
            .is_err()
        );
    }

    fn introduced(r: &crate::structural_result::StructuralResult) -> Vec<&str> {
        r.introduced.iter().map(|d| d.code.as_str()).collect()
    }

    #[test]
    fn a_flow_goes_with_its_docs_and_one_empty_line() {
        let source = "\
flow main() {
  -> DONE
}

/// Old.
@[effects(pure)]
flow old() {
  flow inner() {
    Hi.
  }

  flow other() {
    Hi.
  }
}

const GOLD = 3
";
        let s = session(&[("main.brink", source)]);
        let all = delete_symbol(
            crate::OpenFile::of(&s, "main.brink").expect("there"),
            "old",
            None,
        )
        .unwrap();
        assert!(all.safe, "{:?}", introduced(&all));
        assert_eq!(
            all.new_source.unwrap(),
            "flow main() {\n  -> DONE\n}\n\nconst GOLD = 3\n"
        );
        for (name, left) in [("inner", "other"), ("other", "inner")] {
            let one = delete_symbol(
                crate::OpenFile::of(&s, "main.brink").expect("there"),
                "old",
                Some(name),
            )
            .unwrap();
            assert!(
                one.new_source.as_deref().unwrap().contains(&format!(
                    "flow old() {{\n  flow {left}() {{\n    Hi.\n  }}\n}}\n"
                )),
                "{:?}",
                one.new_source
            );
        }
        let main = session(&[(
            "main.brink",
            "flow main() {\n  -> gone\n}\n\nflow gone() {\n  Hi.\n}\n",
        )]);
        let gone = delete_symbol(
            crate::OpenFile::of(&main, "main.brink").expect("there"),
            "gone",
            None,
        )
        .unwrap();
        assert!(!gone.safe);
    }
}
