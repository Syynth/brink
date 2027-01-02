//! Fixes for a call (`E031`) or a divert (`E176`) with more arguments than its
//! target has parameters.
//!
//! The target gets the *last* arguments. All of them are put on the stack in order,
//! and the target takes as many as it has parameters off the top. So
//! `-> accuse("Hastings", "Poirot")` to a knot with one parameter accuses Poirot,
//! and the fix takes out the first argument, not the last. Function values
//! (`#fn(…)`, `bind(…)`) keep the first ones instead: see
//! [`crate::creation_site_fix`].
//!
//! The story has to stay the same, so there is no fix if:
//!
//! - an argument to take out does something: it has a call or a `++` in it;
//! - a parameter is `ref`. Which argument becomes a reference depends on its
//!   position among all of them, and that changes;
//! - the call is only a part of a larger expression. The extra arguments are still
//!   on the stack then, and the rest of the expression uses them by mistake. In
//!   `x += f(1, 2)`, that is instead of `x`.

use brink_db::ProjectDb;
use brink_ir::{
    AssignOp, Assignment, Diagnostic, DiagnosticCode, DivertPath, DivertTarget, Expr, HirFile,
    HirVisitor, Return, TempDecl, walk_expr,
};
use rowan::TextRange;

use crate::file_edit::FileEdit;
use crate::fix::{Applicability, Fix, FixCx, Fixer};

/// The fix for a call with too many arguments.
pub struct CallArityTrimFixer;

impl Fixer for CallArityTrimFixer {
    fn code(&self) -> DiagnosticCode {
        DiagnosticCode::E031
    }

    fn max_applicability(&self) -> Applicability {
        Applicability::Safe
    }

    fn fixes(&self, cx: &FixCx<'_>, d: &Diagnostic) -> Vec<Fix> {
        trim(cx.db, d).into_iter().collect()
    }
}

/// The fix for a divert, tunnel or thread with too many arguments.
pub struct DivertArityTrimFixer;

impl Fixer for DivertArityTrimFixer {
    fn code(&self) -> DiagnosticCode {
        DiagnosticCode::E176
    }

    fn max_applicability(&self) -> Applicability {
        Applicability::Safe
    }

    fn fixes(&self, cx: &FixCx<'_>, d: &Diagnostic) -> Vec<Fix> {
        trim(cx.db, d).into_iter().collect()
    }
}

fn trim(db: &ProjectDb, d: &Diagnostic) -> Option<Fix> {
    let expected = parameter_count(db, d)?;
    let written = crate::language::arguments(db, d.file, d.range)?;
    let acts = acting_arguments(db.hir(d.file)?, d.range)?;
    if acts.len() != written.list.len() {
        return None;
    }
    let extra = acts
        .len()
        .checked_sub(expected)
        .filter(|extra| *extra > 0)?;
    if acts[..extra].contains(&true) {
        return None;
    }
    let end = written
        .list
        .get(extra)
        .map_or(written.range.end(), |first_kept| first_kept.range.start());
    let name = &db.source(d.file)?[d.range];
    Some(Fix {
        code: d.code,
        title: format!(
            "Remove leading extra argument(s) — `{name}` binds the trailing \
             {expected} argument(s) supplied here"
        ),
        applicability: Applicability::Safe,
        edits: vec![FileEdit {
            file: d.file,
            range: TextRange::new(written.range.start(), end),
            new_text: String::new(),
        }],
        caret: None,
    })
}

/// How many parameters the target at `d` has. `None` if one of them is `ref`.
fn parameter_count(db: &ProjectDb, d: &Diagnostic) -> Option<usize> {
    let (resolutions, _) = db.resolve(d.file)?;
    let target = resolutions.iter().find(|r| r.range == d.range)?.target;
    let params = &db.symbol_index().symbols.get(&target)?.params.clone();
    (!params.iter().any(|param| param.is_ref)).then_some(params.len())
}

/// For each argument of the call or divert to the name at `callee`, whether it does
/// something. `None` if it is a call inside a larger expression.
fn acting_arguments(hir: &HirFile, callee: TextRange) -> Option<Vec<bool>> {
    let mut search = Search {
        callee,
        found: None,
    };
    brink_ir::hir::visit::visit(hir, &mut search);
    search.found
}

struct Search {
    callee: TextRange,
    found: Option<Vec<bool>>,
}

impl Search {
    fn value(&mut self, value: &Expr) {
        if let Expr::Call(path, args) = value
            && path.range == self.callee
        {
            self.found = Some(args.iter().map(acts).collect());
        }
    }
}

impl HirVisitor for Search {
    fn visit_exprs(&self) -> bool {
        // A lambda can have statements in it.
        true
    }

    fn enter_temp_decl(&mut self, temp: &TempDecl) {
        if let Some(value) = &temp.value
            && !temp.synthetic
        {
            self.value(value);
        }
    }

    fn enter_assignment(&mut self, assignment: &Assignment) {
        if assignment.op == AssignOp::Set {
            self.value(&assignment.value);
        }
    }

    fn enter_divert_target(&mut self, target: &DivertTarget) {
        if let DivertPath::Path(path) = &target.path
            && path.range == self.callee
        {
            self.found = Some(target.args.iter().map(acts).collect());
        }
    }

    // `->-> target(args)`
    fn enter_return(&mut self, ret: &Return) {
        if let Some(Expr::DivertTarget(path)) = &ret.value
            && path.range == self.callee
        {
            self.found = Some(ret.onwards_args.iter().map(acts).collect());
        }
    }
}

/// Whether evaluating `expr` can do more than give a value.
fn acts(expr: &Expr) -> bool {
    struct Acts(bool);
    impl HirVisitor for Acts {
        fn visit_exprs(&self) -> bool {
            true
        }
        fn enter_expr(&mut self, expr: &Expr) {
            self.0 |= matches!(expr, Expr::Call(..) | Expr::Postfix(..) | Expr::Fragment(_));
        }
    }
    let mut visitor = Acts(false);
    walk_expr(expr, &mut visitor);
    visitor.0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fix::fixes_at;
    use crate::session::IdeSession;

    fn session_with(dialect: brink_db::Dialect, path: &str, src: &str) -> IdeSession {
        let mut session = IdeSession::new();
        session.set_language_dialect(dialect);
        session.update_source(path, src.to_string());
        session.update_and_analyze(path, src.to_string());
        session
    }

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

    // ── E031: ordinary call, ink ──────────────────────────────────────

    const GREET: &str = "=== greet(name) ===\n~ return \"Hi \" + name\n\n";

    #[test]
    fn e031_ink_drops_the_leading_excess_arguments() {
        // `greet` declares one param; the call over-supplies two. The
        // runtime binds the *trailing* supplied arg (this module's doc),
        // so the Safe trim keeps `"Bob"` and removes the leading `"Al"`.
        let src =
            format!("{GREET}=== main ===\n~ temp r = greet(\"Al\", \"Bob\")\n{{r}}\n-> DONE\n");
        let session = session_with(brink_db::Dialect::Brink, "test.ink", &src);
        let file = session.file_id("test.ink").expect("file id");
        let off = u32::try_from(src.find("greet(\"Al\"").expect("cursor site")).expect("fits");
        let cx = FixCx::new(session.db());
        let fixes = fixes_at(&cx, file, off);
        assert_eq!(
            fixes.len(),
            1,
            "{:?}",
            fixes.iter().map(|f| &f.title).collect::<Vec<_>>()
        );
        assert_eq!(fixes[0].code, DiagnosticCode::E031);
        assert_eq!(fixes[0].applicability, Applicability::Safe);
        assert_eq!(
            applied(&src, &fixes[0]),
            format!("{GREET}=== main ===\n~ temp r = greet(\"Bob\")\n{{r}}\n-> DONE\n")
        );
    }

    #[test]
    fn e031_no_fix_when_a_dropped_argument_has_a_call() {
        // The leading (dropped) argument here is `sideEffect()` — a call,
        // never provably pure — so no fix is offered rather than silently
        // discarding it (narrow, never downgrade).
        let side_effecting = format!(
            "{GREET}=== function sideEffect() ===\n~ return \"z\"\n\n=== main ===\n~ temp r = greet(sideEffect(), \"Bob\")\n{{r}}\n-> DONE\n"
        );
        let session = session_with(brink_db::Dialect::Brink, "test.ink", &side_effecting);
        let file = session.file_id("test.ink").expect("file id");
        let off = u32::try_from(
            side_effecting
                .find("greet(sideEffect()")
                .expect("cursor site"),
        )
        .expect("fits");
        let cx = FixCx::new(session.db());
        assert!(fixes_at(&cx, file, off).is_empty());
    }

    #[test]
    fn e031_reanalysis_clears_the_diagnostic() {
        let src =
            format!("{GREET}=== main ===\n~ temp r = greet(\"Al\", \"Bob\")\n{{r}}\n-> DONE\n");
        let session = session_with(brink_db::Dialect::Brink, "test.ink", &src);
        let file = session.file_id("test.ink").expect("file id");
        let off = u32::try_from(src.find("greet(\"Al\"").expect("cursor site")).expect("fits");
        let cx = FixCx::new(session.db());
        let fixes = fixes_at(&cx, file, off);
        assert_eq!(fixes.len(), 1);
        let patched = applied(&src, &fixes[0]);

        let after = session_with(brink_db::Dialect::Brink, "test.ink", &patched);
        let file = after.file_id("test.ink").expect("file id");
        let diags = after.db().diagnostics(file).expect("diagnostics");
        assert!(
            diags.iter().all(|d| d.code != DiagnosticCode::E031),
            "{diags:?}"
        );
    }

    #[test]
    fn e031_no_offer_when_arity_matches() {
        let src = format!("{GREET}=== main ===\n~ temp r = greet(\"Al\")\n-> DONE\n");
        let session = session_with(brink_db::Dialect::Brink, "test.ink", &src);
        let file = session.file_id("test.ink").expect("file id");
        let off = u32::try_from(src.find("greet(\"Al\")").expect("cursor site")).expect("fits");
        let cx = FixCx::new(session.db());
        assert!(fixes_at(&cx, file, off).is_empty());
    }

    // ── E176: divert-with-args, ink ────────────────────────────────────

    const ACCUSE: &str = "=== accuse(who) ===\nI accuse {who}!\n-> DONE\n\n";

    #[test]
    fn e176_ink_drops_the_leading_excess_argument() {
        let src = format!("{ACCUSE}=== main ===\n-> accuse(\"Hastings\", \"Poirot\")\n");
        let session = session_with(brink_db::Dialect::Brink, "test.ink", &src);
        let file = session.file_id("test.ink").expect("file id");
        let off =
            u32::try_from(src.find("accuse(\"Hastings\"").expect("cursor site")).expect("fits");
        let cx = FixCx::new(session.db());
        let fixes = fixes_at(&cx, file, off);
        assert_eq!(
            fixes.len(),
            1,
            "{:?}",
            fixes.iter().map(|f| &f.title).collect::<Vec<_>>()
        );
        assert_eq!(fixes[0].code, DiagnosticCode::E176);
        assert_eq!(fixes[0].applicability, Applicability::Safe);
        assert_eq!(
            applied(&src, &fixes[0]),
            format!("{ACCUSE}=== main ===\n-> accuse(\"Poirot\")\n")
        );
    }

    #[test]
    fn e176_no_fix_when_a_dropped_argument_has_a_call() {
        let src = format!(
            "{ACCUSE}=== function sideEffect() ===\n~ return \"z\"\n\n=== main ===\n-> accuse(sideEffect(), \"Poirot\")\n"
        );
        let session = session_with(brink_db::Dialect::Brink, "test.ink", &src);
        let file = session.file_id("test.ink").expect("file id");
        let off =
            u32::try_from(src.find("accuse(sideEffect()").expect("cursor site")).expect("fits");
        let cx = FixCx::new(session.db());
        assert!(fixes_at(&cx, file, off).is_empty());
    }

    #[test]
    fn e176_reanalysis_clears_the_diagnostic() {
        let src = format!("{ACCUSE}=== main ===\n-> accuse(\"Hastings\", \"Poirot\")\n");
        let session = session_with(brink_db::Dialect::Brink, "test.ink", &src);
        let file = session.file_id("test.ink").expect("file id");
        let off =
            u32::try_from(src.find("accuse(\"Hastings\"").expect("cursor site")).expect("fits");
        let cx = FixCx::new(session.db());
        let fixes = fixes_at(&cx, file, off);
        assert_eq!(fixes.len(), 1);
        let patched = applied(&src, &fixes[0]);

        let after = session_with(brink_db::Dialect::Brink, "test.ink", &patched);
        let file = after.file_id("test.ink").expect("file id");
        let diags = after.db().diagnostics(file).expect("diagnostics");
        assert!(
            diags.iter().all(|d| d.code != DiagnosticCode::E176),
            "{diags:?}"
        );
    }

    #[test]
    fn e176_no_offer_when_arity_matches() {
        let src = format!("{ACCUSE}=== main ===\n-> accuse(\"Hastings\")\n");
        let session = session_with(brink_db::Dialect::Brink, "test.ink", &src);
        let file = session.file_id("test.ink").expect("file id");
        let off =
            u32::try_from(src.find("accuse(\"Hastings\")").expect("cursor site")).expect("fits");
        let cx = FixCx::new(session.db());
        assert!(fixes_at(&cx, file, off).is_empty());
    }

    // ── native surface ───────────────────────────────────────────────

    #[test]
    fn e031_native_drops_the_leading_excess_arguments() {
        let src = "fn greet(name) >{\n  return \"Hi \" + name\n}\n\nflow main() {\n  ~ let r = greet(\"Al\", \"Bob\")\n  {r}\n  -> END\n}\n";
        let session = session_with(brink_db::Dialect::Brink, "test.brink", src);
        let file = session.file_id("test.brink").expect("file id");
        let off = u32::try_from(src.find("greet(\"Al\"").expect("cursor site")).expect("fits");
        let cx = FixCx::new(session.db());
        let fixes = fixes_at(&cx, file, off);
        assert_eq!(
            fixes.len(),
            1,
            "{:?}",
            fixes.iter().map(|f| &f.title).collect::<Vec<_>>()
        );
        assert_eq!(fixes[0].code, DiagnosticCode::E031);
        assert_eq!(fixes[0].applicability, Applicability::Safe);
        assert_eq!(
            applied(src, &fixes[0]),
            "fn greet(name) >{\n  return \"Hi \" + name\n}\n\nflow main() {\n  ~ let r = greet(\"Bob\")\n  {r}\n  -> END\n}\n"
        );
    }

    #[test]
    fn e176_native_drops_the_leading_excess_argument() {
        let src = "flow accuse(who) {\n  I accuse {who}!\n}\n\nflow main() {\n  -> accuse(\"Hastings\", \"Poirot\")\n}\n";
        let session = session_with(brink_db::Dialect::Brink, "test.brink", src);
        let file = session.file_id("test.brink").expect("file id");
        let off =
            u32::try_from(src.find("accuse(\"Hastings\"").expect("cursor site")).expect("fits");
        let cx = FixCx::new(session.db());
        let fixes = fixes_at(&cx, file, off);
        assert_eq!(
            fixes.len(),
            1,
            "{:?}",
            fixes.iter().map(|f| &f.title).collect::<Vec<_>>()
        );
        assert_eq!(fixes[0].code, DiagnosticCode::E176);
        assert_eq!(fixes[0].applicability, Applicability::Safe);
        assert_eq!(
            applied(src, &fixes[0]),
            "flow accuse(who) {\n  I accuse {who}!\n}\n\nflow main() {\n  -> accuse(\"Poirot\")\n}\n"
        );
    }

    // ── review findings: soundness narrowing ────────────────────────────

    #[test]
    fn e031_no_fix_when_the_call_is_not_the_entire_rhs() {
        // BLOCKING finding: `1 + greet(...)` is not isolated. `greet`
        // leaks its leading arg `"Al"` onto the shared stack beneath its
        // own return value; `+`'s pop then reads that leaked value as its
        // other operand instead of `1` (before any fix: `Add` pops
        // `"Hi Bob"` and `"Al"`, and `1` is left stranded). Trimming the
        // leading arg would remove that leak entirely and compute
        // `1 + "Hi Bob"` instead — a different result from the diagnosed
        // program's actual one, so no fix may be offered here.
        let src =
            format!("{GREET}=== main ===\n~ temp r = 1 + greet(\"Al\", \"Bob\")\n{{r}}\n-> DONE\n");
        let session = session_with(brink_db::Dialect::Brink, "test.ink", &src);
        let file = session.file_id("test.ink").expect("file id");
        let off = u32::try_from(src.find("greet(\"Al\"").expect("cursor site")).expect("fits");
        let cx = FixCx::new(session.db());
        assert!(fixes_at(&cx, file, off).is_empty());
    }

    #[test]
    fn e031_native_no_fix_when_the_call_is_not_the_entire_rhs() {
        // The same in `.brink`.
        let src = "fn greet(name) >{\n  return \"Hi \" + name\n}\n\nflow main() {\n  ~ let r = 1 + greet(\"Al\", \"Bob\")\n  {r}\n  -> END\n}\n";
        let session = session_with(brink_db::Dialect::Brink, "test.brink", src);
        let file = session.file_id("test.brink").expect("file id");
        let off = u32::try_from(src.find("greet(\"Al\"").expect("cursor site")).expect("fits");
        let cx = FixCx::new(session.db());
        assert!(fixes_at(&cx, file, off).is_empty());
    }

    #[test]
    fn e031_no_fix_when_the_call_is_added_to_a_variable() {
        // The variable is already on the stack, and the extra argument gets between
        // it and what the call returns. This one prints `3`, and without the `1` it
        // would print `102`.
        for (path, src) in [
            (
                "test.ink",
                "=== function f(a) ===\n~ return a\n=== main ===\n~ temp t = 100\n~ t += f(1, 2)\n{t}\n-> DONE\n",
            ),
            (
                "test.brink",
                "fn f(a: int): int {\n  return a;\n}\n\nflow main() {\n  ~ let t = 100\n  ~ t += f(1, 2)\n  {t}\n  -> END\n}\n",
            ),
        ] {
            let session = session_with(brink_db::Dialect::Brink, path, src);
            let file = session.file_id(path).expect("file id");
            let diagnostics = session.db().diagnostics(file).expect("diagnostics");
            let codes: Vec<_> = diagnostics.iter().map(|d| d.code).collect();
            assert!(codes.contains(&DiagnosticCode::E031), "{path}: {codes:?}");
            let off = u32::try_from(src.find("f(1, 2)").expect("cursor site")).expect("fits");
            let titles: Vec<_> = fixes_at(&FixCx::new(session.db()), file, off)
                .into_iter()
                .map(|fix| fix.title)
                .collect();
            assert_eq!(titles, Vec::<String>::new(), "{path}");
        }
    }

    #[test]
    fn e031_a_call_in_parentheses_is_still_the_entire_rhs() {
        let src =
            format!("{GREET}=== main ===\n~ temp r = (greet(\"Al\", \"Bob\"))\n{{r}}\n-> DONE\n");
        let session = session_with(brink_db::Dialect::Brink, "test.ink", &src);
        let file = session.file_id("test.ink").expect("file id");
        let off = u32::try_from(src.find("greet(\"Al\"").expect("cursor site")).expect("fits");
        let fixes = fixes_at(&FixCx::new(session.db()), file, off);
        assert_eq!(fixes.len(), 1);
        assert_eq!(applied(&src, &fixes[0]), src.replace("\"Al\", ", ""));
    }

    #[test]
    fn e031_no_fix_when_the_target_declares_a_ref_param() {
        // BLOCKING finding: `heal`'s `ref h` binds by *declared* position
        // (`lower_call_args`) while the runtime binds the *value* by
        // *trailing* position — trimming the leading args re-indexes which
        // supplied argument lands on `h`, flipping write-back. Before any
        // fix, arg0 (`hp`, a pointer) binds nothing since the callee only
        // binds its trailing 2 args, so `{hp}` stays `10`; the withheld
        // trim (`heal(hp, 5)`) would make arg0 bind `h` for real and
        // `{hp}` become `15`. No fix may be offered here.
        let src = "VAR hp = 10\n=== function heal(ref h, amt) ===\n~ h = h + amt\n~ return h\n\n=== main ===\n~ temp r = heal(hp, hp, 5)\n{hp}\n-> DONE\n";
        let session = session_with(brink_db::Dialect::Brink, "test.ink", src);
        let file = session.file_id("test.ink").expect("file id");
        let off = u32::try_from(src.find("heal(hp, hp").expect("cursor site")).expect("fits");
        let cx = FixCx::new(session.db());
        assert!(fixes_at(&cx, file, off).is_empty());
    }

    // ── review finding: `expected == 0` arm coverage ─────────────────────

    const SHOUT: &str = "=== function shout() ===\n~ return \"Yo!\"\n\n";

    #[test]
    fn e031_ink_zero_params_drops_every_argument() {
        // `build_trim_fix`'s `expected == 0` arm: a zero-declared-param
        // target over-supplied with one argument trims to a bare `()`,
        // and the result must still parse and clear the diagnostic.
        let src = format!("{SHOUT}=== main ===\n~ temp r = shout(\"extra\")\n{{r}}\n-> DONE\n");
        let session = session_with(brink_db::Dialect::Brink, "test.ink", &src);
        let file = session.file_id("test.ink").expect("file id");
        let off = u32::try_from(src.find("shout(\"extra\")").expect("cursor site")).expect("fits");
        let cx = FixCx::new(session.db());
        let fixes = fixes_at(&cx, file, off);
        assert_eq!(fixes.len(), 1);
        let patched = applied(&src, &fixes[0]);
        assert_eq!(
            patched,
            format!("{SHOUT}=== main ===\n~ temp r = shout()\n{{r}}\n-> DONE\n")
        );

        let after = session_with(brink_db::Dialect::Brink, "test.ink", &patched);
        let after_file = after.file_id("test.ink").expect("file id");
        let parse = brink_syntax::parse(&patched);
        assert!(
            parse.errors().is_empty(),
            "trimmed source must still parse cleanly: {:?}",
            parse.errors()
        );
        let diags = after.db().diagnostics(after_file).expect("diagnostics");
        assert!(
            diags.iter().all(|d| d.code != DiagnosticCode::E031),
            "{diags:?}"
        );
    }

    #[test]
    fn e031_native_zero_params_drops_every_argument() {
        let src = "fn shout() >{\n  return \"Yo!\"\n}\n\nflow main() {\n  ~ let r = shout(\"extra\")\n  {r}\n  -> END\n}\n";
        let session = session_with(brink_db::Dialect::Brink, "test.brink", src);
        let file = session.file_id("test.brink").expect("file id");
        let off = u32::try_from(src.find("shout(\"extra\")").expect("cursor site")).expect("fits");
        let cx = FixCx::new(session.db());
        let fixes = fixes_at(&cx, file, off);
        assert_eq!(fixes.len(), 1);
        let patched = applied(src, &fixes[0]);
        assert_eq!(
            patched,
            "fn shout() >{\n  return \"Yo!\"\n}\n\nflow main() {\n  ~ let r = shout()\n  {r}\n  -> END\n}\n"
        );

        let after = session_with(brink_db::Dialect::Brink, "test.brink", &patched);
        let after_file = after.file_id("test.brink").expect("file id");
        let parse = brink_syntax_native::parse(&patched);
        assert!(
            parse.errors().is_empty(),
            "trimmed source must still parse cleanly: {:?}",
            parse.errors()
        );
        let diags = after.db().diagnostics(after_file).expect("diagnostics");
        assert!(
            diags.iter().all(|d| d.code != DiagnosticCode::E031),
            "{diags:?}"
        );
    }

    #[test]
    fn e176_ink_zero_params_drops_every_argument() {
        // A weave `Label` (`- (lbl)`) declares no params at all — the
        // `E176` shape of the same `expected == 0` arm.
        let src = "=== target ===\n= stitch\n- (lbl)\nHello\n-> DONE\n\n=== main ===\n-> target.stitch.lbl(\"extra\")\n";
        let session = session_with(brink_db::Dialect::Brink, "test.ink", src);
        let file = session.file_id("test.ink").expect("file id");
        let off = u32::try_from(src.find("target.stitch.lbl").expect("cursor site")).expect("fits");
        let cx = FixCx::new(session.db());
        let fixes = fixes_at(&cx, file, off);
        assert_eq!(
            fixes.len(),
            1,
            "{:?}",
            fixes.iter().map(|f| &f.title).collect::<Vec<_>>()
        );
        let patched = applied(src, &fixes[0]);
        assert_eq!(
            patched,
            "=== target ===\n= stitch\n- (lbl)\nHello\n-> DONE\n\n=== main ===\n-> target.stitch.lbl()\n"
        );

        let after = session_with(brink_db::Dialect::Brink, "test.ink", &patched);
        let after_file = after.file_id("test.ink").expect("file id");
        let parse = brink_syntax::parse(&patched);
        assert!(
            parse.errors().is_empty(),
            "trimmed source must still parse cleanly: {:?}",
            parse.errors()
        );
        let diags = after.db().diagnostics(after_file).expect("diagnostics");
        assert!(
            diags.iter().all(|d| d.code != DiagnosticCode::E176),
            "{diags:?}"
        );
    }

    // ── review finding: sibling shapes ───────────────────────────────────

    #[test]
    fn e176_ink_thread_start_drops_the_leading_excess_argument() {
        // `<- knot(args)`, as well as a plain divert.
        let src = format!("{ACCUSE}=== main ===\n<- accuse(\"Hastings\", \"Poirot\")\n");
        let session = session_with(brink_db::Dialect::Brink, "test.ink", &src);
        let file = session.file_id("test.ink").expect("file id");
        let off =
            u32::try_from(src.find("accuse(\"Hastings\"").expect("cursor site")).expect("fits");
        let cx = FixCx::new(session.db());
        let fixes = fixes_at(&cx, file, off);
        assert_eq!(
            fixes.len(),
            1,
            "{:?}",
            fixes.iter().map(|f| &f.title).collect::<Vec<_>>()
        );
        assert_eq!(fixes[0].code, DiagnosticCode::E176);
        assert_eq!(
            applied(&src, &fixes[0]),
            format!("{ACCUSE}=== main ===\n<- accuse(\"Poirot\")\n")
        );
    }

    #[test]
    fn e176_native_splice_drops_the_leading_excess_argument() {
        // `<- knot(args)` inside a `{? … }` choice point.
        let src = "flow options(a, b) {\n  {a} {b}\n}\n\nflow main() {\n  {?\n    <- options(\"gold\", 2, 3)\n  }\n}\n";
        let session = session_with(brink_db::Dialect::Brink, "test.brink", src);
        let file = session.file_id("test.brink").expect("file id");
        let off = u32::try_from(src.find("options(\"gold\"").expect("cursor site")).expect("fits");
        let cx = FixCx::new(session.db());
        let fixes = fixes_at(&cx, file, off);
        assert_eq!(
            fixes.len(),
            1,
            "{:?}",
            fixes.iter().map(|f| &f.title).collect::<Vec<_>>()
        );
        assert_eq!(fixes[0].code, DiagnosticCode::E176);
        assert_eq!(
            applied(src, &fixes[0]),
            "flow options(a, b) {\n  {a} {b}\n}\n\nflow main() {\n  {?\n    <- options(2, 3)\n  }\n}\n"
        );
    }

    #[test]
    fn e176_ink_tunnel_call_drops_the_leading_excess_argument() {
        // The tunnel-call spelling (`-> knot(args) ->`) reuses the same
        // `DivertTargetWithArgs` node a plain divert does — previously
        // untested as its own shape.
        let src =
            format!("{ACCUSE}=== main ===\n-> accuse(\"Hastings\", \"Poirot\") ->\n-> DONE\n");
        let session = session_with(brink_db::Dialect::Brink, "test.ink", &src);
        let file = session.file_id("test.ink").expect("file id");
        let off =
            u32::try_from(src.find("accuse(\"Hastings\"").expect("cursor site")).expect("fits");
        let cx = FixCx::new(session.db());
        let fixes = fixes_at(&cx, file, off);
        assert_eq!(
            fixes.len(),
            1,
            "{:?}",
            fixes.iter().map(|f| &f.title).collect::<Vec<_>>()
        );
        assert_eq!(fixes[0].code, DiagnosticCode::E176);
        assert_eq!(
            applied(&src, &fixes[0]),
            format!("{ACCUSE}=== main ===\n-> accuse(\"Poirot\") ->\n-> DONE\n")
        );
    }

    #[test]
    fn e176_ink_tunnel_onwards_redirect_drops_the_leading_excess_argument() {
        // A tunnel *redirect* (`->-> target(args)`). Both versions print `3`.
        let src = "-> a ->\n=== a ===\n->-> b(5, 3)\n=== b(x) ===\n{x}\n-> END\n";
        let session = session_with(brink_db::Dialect::Brink, "test.ink", src);
        let file = session.file_id("test.ink").expect("file id");
        let off = u32::try_from(src.find("b(5, 3)").expect("cursor site")).expect("fits");
        let cx = FixCx::new(session.db());
        let fixes = fixes_at(&cx, file, off);
        assert_eq!(
            fixes.len(),
            1,
            "{:?}",
            fixes.iter().map(|f| &f.title).collect::<Vec<_>>()
        );
        assert_eq!(fixes[0].code, DiagnosticCode::E176);
        assert_eq!(
            applied(src, &fixes[0]),
            "-> a ->\n=== a ===\n->-> b(3)\n=== b(x) ===\n{x}\n-> END\n"
        );
    }
}
