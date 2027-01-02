//! Fix for `call(f, …)` and `bind(f, …)` with more arguments than `f` takes
//! (`E063`).
//!
//! The same code is also about other problems with such a call. Those have no fix,
//! because the right function or value can't be known. What kind it is comes from the
//! facts the check itself uses, not from its message.

use brink_analyzer::{ValueCallFact, ValueCallKind};
use brink_db::ProjectDb;
use brink_ir::{Diagnostic, DiagnosticCode, SymbolKind};
use rowan::TextRange;

use crate::file_edit::FileEdit;
use crate::fix::{Applicability, Fix, FixCx, Fixer};

/// Takes out the last arguments of a `call` or `bind`. They were ignored.
pub struct ValueCallArityFixer;

impl Fixer for ValueCallArityFixer {
    fn code(&self) -> DiagnosticCode {
        DiagnosticCode::E063
    }

    /// It deletes what the author wrote, and may not be what they meant.
    fn max_applicability(&self) -> Applicability {
        Applicability::Suggested
    }

    fn fixes(&self, cx: &FixCx<'_>, d: &Diagnostic) -> Vec<Fix> {
        trim(cx.db, d).into_iter().collect()
    }
}

fn trim(db: &ProjectDb, d: &Diagnostic) -> Option<Fix> {
    let verb = &db.source(d.file)?[d.range];
    if !matches!(verb, "call" | "bind") {
        return None;
    }
    let keep = match fact_at(db, d)?.kind {
        ValueCallKind::ArityMismatch { expected, got } if got > expected => expected,
        ValueCallKind::OverBind { available, got } if got > available => available,
        _ => return None,
    };
    let args = crate::language::arguments(db, d.file, d.range)?;
    // The first argument is the function.
    let last_kept = args.list.get(keep)?;
    args.list.get(keep + 1)?;
    Some(Fix {
        code: d.code,
        title: format!(
            "Remove extra argument(s) — `{verb}` accepts {keep} argument(s) after the callee here"
        ),
        applicability: Applicability::Suggested,
        edits: vec![FileEdit {
            file: d.file,
            range: TextRange::new(last_kept.range.end(), args.range.end()),
            new_text: String::new(),
        }],
        caret: None,
    })
}

/// What the types of the body around `d` say about the call there.
fn fact_at(db: &ProjectDb, d: &Diagnostic) -> Option<ValueCallFact> {
    let index = db.symbol_index();
    let mut bodies: Vec<_> = index
        .symbols
        .values()
        .filter(|it| it.file == d.file && matches!(it.kind, SymbolKind::Knot | SymbolKind::Stitch))
        .map(|it| it.id)
        .collect();
    bodies.sort();
    bodies.into_iter().find_map(|id| {
        let body = db.infer_body(id)?;
        let fact = body.value_calls.iter().find(|fact| fact.range == d.range)?;
        Some(fact.clone())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fix::fixes_at;
    use brink_db::ProjectDb;

    fn strict_session_with(src: &str) -> ProjectDb {
        let mut session = ProjectDb::new();
        session.set_analysis_options(brink_db::AnalysisOptions {
            dialect: brink_db::Dialect::Brink,
            types: Some(brink_db::TypePolicy::Strict),
            ..brink_db::AnalysisOptions::default()
        });
        session.set_file("test.ink", src.to_string());
        session
    }

    /// Apply a fix's edits to `src`. The logic under test is the fixer's;
    /// this only splices.
    fn applied(src: &str, fix: &Fix) -> String {
        let mut out = src.to_owned();
        let mut edits: Vec<&FileEdit> = fix.edits.iter().collect();
        edits.sort_by_key(|e| std::cmp::Reverse(e.range.start()));
        for e in edits {
            out.replace_range(
                usize::from(e.range.start())..usize::from(e.range.end()),
                &e.new_text,
            );
        }
        out
    }

    const HEAL: &str = "=== function heal(hp, amount) ===\n~ return hp + amount\n\n";

    #[test]
    fn offers_trim_for_call_over_arity() {
        let src = format!(
            "{HEAL}=== main ===\n~ temp f = #fn(heal)\n~ temp r = call(f, 1, 2, 3)\n-> DONE\n"
        );
        let session = strict_session_with(&src);
        let file = session.file_id("test.ink").expect("file id");
        let off = u32::try_from(src.find("(f, 1, 2, 3)").expect("cursor site") - 4).expect("fits");
        let cx = FixCx::new(&session);
        let fixes = fixes_at(&cx, file, off);
        let titles: Vec<&String> = fixes.iter().map(|f| &f.title).collect();
        assert_eq!(fixes.len(), 1, "{titles:?}");
        assert_eq!(fixes[0].code, DiagnosticCode::E063);
        assert_eq!(fixes[0].applicability, Applicability::Suggested);
        assert_eq!(
            fixes[0].title,
            "Remove extra argument(s) — `call` accepts 2 argument(s) after the callee here"
        );
        assert_eq!(
            applied(&src, &fixes[0]),
            format!(
                "{HEAL}=== main ===\n~ temp f = #fn(heal)\n~ temp r = call(f, 1, 2)\n-> DONE\n"
            )
        );
    }

    #[test]
    fn offers_trim_for_call_and_bind_in_brink() {
        for verb in ["call", "bind"] {
            let source = |args: &str| {
                format!(
                    "fn add(a: int, b: int): int {{\n  return a + b;\n}}\n\nfn go() {{\n  let f = add;\n  let r = {verb}(f, {args});\n}}\n"
                )
            };
            let src = source("1, 2, 3");
            let mut session = ProjectDb::new();
            session.set_file("test.brink", src.clone());
            let file = session.file_id("test.brink").expect("file id");
            let off = u32::try_from(src.find(verb).expect("cursor site")).expect("fits");
            let mut fixes = fixes_at(&FixCx::new(&session), file, off);
            fixes.retain(|fix| fix.code == DiagnosticCode::E063);
            assert_eq!(fixes.len(), 1, "{verb}");
            assert_eq!(applied(&src, &fixes[0]), source("1, 2"));
        }
    }

    #[test]
    fn trim_edit_reanalysis_clears_e063() {
        let src = format!(
            "{HEAL}=== main ===\n~ temp f = #fn(heal)\n~ temp r = call(f, 1, 2, 3)\n-> DONE\n"
        );
        let session = strict_session_with(&src);
        let file = session.file_id("test.ink").expect("file id");
        let off = u32::try_from(src.find("(f, 1, 2, 3)").expect("cursor site") - 4).expect("fits");
        let cx = FixCx::new(&session);
        let fixes = fixes_at(&cx, file, off);
        assert_eq!(fixes.len(), 1);
        let patched = applied(&src, &fixes[0]);

        let after = strict_session_with(&patched);
        let file = after.file_id("test.ink").expect("file id");
        let diags = after.diagnostics(file).expect("diagnostics");
        assert!(
            diags.iter().all(|d| d.code != DiagnosticCode::E063),
            "{diags:?}"
        );
    }

    #[test]
    fn no_edit_when_closing_paren_is_missing() {
        // Unterminated `call(...)` — same parse-error-recovery hazard as
        // `creation_site_fix`: the FUNCTION_CALL node never gets an
        // `R_PAREN` token, so assuming `text_range().end() - 1` is `)` would
        // silently fuse "3" with whatever follows.
        let src = format!(
            "{HEAL}=== main ===\n~ temp f = #fn(heal)\n~ temp r = call(f, 1, 2, 3\n-> DONE\n"
        );
        let session = strict_session_with(&src);
        let file = session.file_id("test.ink").expect("file id");
        let diags = session.diagnostics(file).expect("diagnostics");
        let e063 = diags.iter().find(|d| d.code == DiagnosticCode::E063);
        assert!(
            e063.is_some(),
            "fixture must still carry an E063 to fix: {diags:?}"
        );
        let cx = FixCx::new(&session);
        assert!(
            ValueCallArityFixer
                .fixes(&cx, e063.expect("just asserted above"))
                .is_empty()
        );
    }

    #[test]
    fn offers_trim_for_bind_over_binding() {
        let src = format!(
            "{HEAL}=== main ===\n~ temp f = #fn(heal)\n~ temp g = bind(f, 1, 2, 3)\n-> DONE\n"
        );
        let session = strict_session_with(&src);
        let file = session.file_id("test.ink").expect("file id");
        let off = u32::try_from(src.find("(f, 1, 2, 3)").expect("cursor site") - 4).expect("fits");
        let cx = FixCx::new(&session);
        let fixes = fixes_at(&cx, file, off);
        let titles: Vec<&String> = fixes.iter().map(|f| &f.title).collect();
        assert_eq!(fixes.len(), 1, "{titles:?}");
        assert!(fixes[0].title.contains("`bind`"), "{}", fixes[0].title);
        assert_eq!(
            applied(&src, &fixes[0]),
            format!(
                "{HEAL}=== main ===\n~ temp f = #fn(heal)\n~ temp g = bind(f, 1, 2)\n-> DONE\n"
            )
        );
    }

    #[test]
    fn no_offer_under_gradual_types() {
        // `value_calls` is recorded unconditionally but only *reported* by
        // strict mode — no diagnostic under gradual, so no fix.
        let src = format!(
            "{HEAL}=== main ===\n~ temp f = #fn(heal)\n~ temp r = call(f, 1, 2, 3)\n-> DONE\n"
        );
        let mut session = ProjectDb::new();
        session.set_analysis_options(brink_db::AnalysisOptions {
            dialect: brink_db::Dialect::Brink,
            ..brink_db::AnalysisOptions::default()
        });
        // `types` defaults to `Strict` under `dialect = brink` (issue #1127
        // ruling) — force `Gradual` explicitly so this test actually
        // exercises the "no diagnostic under gradual" case it's named for.
        session.set_analysis_options(brink_db::AnalysisOptions {
            types: Some(brink_db::TypePolicy::Gradual),
            ..session.analysis_options().clone()
        });
        session.set_file("test.ink", src.clone());
        let file = session.file_id("test.ink").expect("file id");
        let off = u32::try_from(src.find("(f, 1, 2, 3)").expect("cursor site") - 4).expect("fits");
        let cx = FixCx::new(&session);
        assert!(fixes_at(&cx, file, off).is_empty());
    }

    #[test]
    fn no_offer_when_arity_matches() {
        let src = format!(
            "{HEAL}=== main ===\n~ temp f = #fn(heal)\n~ temp r = call(f, 1, 2)\n-> DONE\n"
        );
        let session = strict_session_with(&src);
        let file = session.file_id("test.ink").expect("file id");
        let off = u32::try_from(src.find("(f, 1, 2)").expect("cursor site") - 4).expect("fits");
        let cx = FixCx::new(&session);
        assert!(fixes_at(&cx, file, off).is_empty());
    }
}
