//! Fixes for `#fn(target, args…)` with too many arguments (`E081`), or without one
//! for a `ref` parameter (`E080`).
//!
//! The arguments are for the first parameters, in order, so the last ones are the
//! extra ones. A `ref` parameter has to be given a variable that exists as long as
//! the story, which is a `VAR`. The fix adds the one with the same name as the
//! parameter.

use brink_db::ProjectDb;
use brink_ir::source_tools::Arguments;
use brink_ir::{
    Diagnostic, DiagnosticCode, Expr, FnLiteral, HirFile, HirVisitor, SymbolIndex, SymbolInfo,
    SymbolKind,
};
use rowan::TextRange;

use crate::file_edit::FileEdit;
use crate::fix::{Applicability, Fix, FixCx, Fixer};

/// Takes out the arguments of a `#fn(…)` that its target has no parameters for.
pub struct TrimFnLiteralArgsFixer;

impl Fixer for TrimFnLiteralArgsFixer {
    fn code(&self) -> DiagnosticCode {
        DiagnosticCode::E081
    }

    /// It deletes what the author wrote, and may not be what they meant.
    fn max_applicability(&self) -> Applicability {
        Applicability::Suggested
    }

    fn fixes(&self, cx: &FixCx<'_>, d: &Diagnostic) -> Vec<Fix> {
        trim(cx.db, d).into_iter().collect()
    }
}

/// Adds the variables for the `ref` parameters of a `#fn(…)` that have none.
pub struct BindRefArgsFixer;

impl Fixer for BindRefArgsFixer {
    fn code(&self) -> DiagnosticCode {
        DiagnosticCode::E080
    }

    /// The same name is a good sign, not proof.
    fn max_applicability(&self) -> Applicability {
        Applicability::Suggested
    }

    fn fixes(&self, cx: &FixCx<'_>, d: &Diagnostic) -> Vec<Fix> {
        bind(cx.db, d).into_iter().collect()
    }
}

fn trim(db: &ProjectDb, d: &Diagnostic) -> Option<Fix> {
    let Site { target, args } = site_at(db, d)?;
    let keep = target.params.len();
    args.list.get(keep)?;
    let start = match keep.checked_sub(1) {
        Some(last_kept) => args.list.get(last_kept)?.range.end(),
        None => args.range.start(),
    };
    Some(fix(
        d,
        format!(
            "Remove extra argument(s) — `{}` declares {keep} parameter(s)",
            target.name
        ),
        TextRange::new(start, args.range.end()),
        String::new(),
    ))
}

fn bind(db: &ProjectDb, d: &Diagnostic) -> Option<Fix> {
    let Site { target, args } = site_at(db, d)?;
    // One with an argument that isn't a `VAR` would still have a problem.
    let has_wrong_argument = db.diagnostics(d.file)?.iter().any(|other| {
        other.code == DiagnosticCode::E080
            && args
                .list
                .iter()
                .any(|arg| arg.range.contains_range(other.range))
    });
    if has_wrong_argument {
        return None;
    }
    let vars = bind_ref_vars(&db.symbol_index(), &target.params, args.list.len())?;
    let names = vars
        .iter()
        .map(|name| format!("`{name}`"))
        .collect::<Vec<_>>()
        .join(", ");
    let noun = if vars.len() == 1 {
        "argument"
    } else {
        "arguments"
    };
    let end = args
        .list
        .last()
        .map_or(args.range.start(), |last| last.range.end());
    Some(fix(
        d,
        format!("Bind {names} as the ref {noun} for `{}`", target.name),
        TextRange::empty(end),
        format!(", {}", vars.join(", ")),
    ))
}

fn fix(d: &Diagnostic, title: String, range: TextRange, new_text: String) -> Fix {
    Fix {
        code: d.code,
        title,
        applicability: Applicability::Suggested,
        edits: vec![FileEdit {
            file: d.file,
            range,
            new_text,
        }],
        caret: None,
    }
}

/// A `#fn(…)`: the function it is of, and its arguments.
struct Site {
    target: SymbolInfo,
    args: Arguments,
}

/// The innermost `#fn(…)` that `d` is about or inside of.
fn site_at(db: &ProjectDb, d: &Diagnostic) -> Option<Site> {
    let callee = literal_at(db.hir(d.file)?, d.range)?;
    let (resolutions, _) = db.resolve(d.file)?;
    let id = resolutions.iter().find(|r| r.range == callee)?.target;
    let index = db.symbol_index();
    let target = index.symbols.get(&id)?;
    let is_function = matches!(target.kind, SymbolKind::Knot | SymbolKind::Stitch)
        && target.detail.as_deref() == Some("function");
    is_function.then_some(Site {
        target: target.clone(),
        args: crate::language::arguments(db, d.file, callee)?,
    })
}

/// The name in the innermost `#fn(name, …)` around `at`.
fn literal_at(hir: &HirFile, at: TextRange) -> Option<TextRange> {
    struct Search {
        at: TextRange,
        found: Option<(TextRange, TextRange)>,
    }
    impl HirVisitor for Search {
        fn visit_exprs(&self) -> bool {
            true
        }
        fn enter_expr(&mut self, expr: &Expr) {
            let Expr::FnLiteral(FnLiteral { ptr, target, .. }) = expr else {
                return;
            };
            let range = ptr.text_range();
            if range.contains_range(self.at)
                && self.found.is_none_or(|(best, _)| range.len() <= best.len())
            {
                self.found = Some((range, target.range));
            }
        }
    }
    let mut search = Search { at, found: None };
    brink_ir::hir::visit::visit_with_decl_initializers(hir, &mut search);
    search.found.map(|(_, name)| name)
}

/// The durable global `VAR` names that fill the E080 fix's missing bound
/// arguments, in parameter order.
///
/// The span that needs filling is `[args_len, last_ref_idx]` — up to and
/// including the *last* declared `ref` param, since any `ref` param at or
/// after `args_len` is unbound and every position up to it must get a real
/// value to keep the bound args a contiguous prefix. A trailing `val` param
/// *after* the last `ref` param needs no value (val params never require
/// binding); a `val` param *inside* the span does, and there is no safe
/// value to synthesize for it, so no fix is offered in that case.
fn bind_ref_vars(
    index: &SymbolIndex,
    params: &[brink_ir::ParamInfo],
    args_len: usize,
) -> Option<Vec<String>> {
    let last_ref_idx = params.iter().rposition(|p| p.is_ref)?;
    if last_ref_idx < args_len {
        return None;
    }
    let span = params.get(args_len..=last_ref_idx)?;
    if !span.iter().all(|p| p.is_ref) {
        return None;
    }

    let mut vars = Vec::with_capacity(span.len());
    for p in span {
        vars.push(matching_global_var(index, &p.name)?);
    }
    if vars.is_empty() {
        return None;
    }
    Some(vars)
}

/// An unambiguous durable global `VAR` (or `#@local` flow-local, same
/// `SymbolKind::Variable` at this layer — `fn_values`'s own E080 rule treats
/// them identically) named exactly `name`. `None` when no such symbol
/// exists or more than one does (an ambiguous project-wide name — fail safe
/// by not offering a fix rather than guessing which one the author meant).
fn matching_global_var(index: &SymbolIndex, name: &str) -> Option<String> {
    let ids = index.by_name.get(name)?;
    let mut vars = ids.iter().filter(|id| {
        index
            .symbols
            .get(id)
            .is_some_and(|s| s.kind == SymbolKind::Variable)
    });
    let first = vars.next()?;
    if vars.next().is_some() {
        return None;
    }
    index.symbols.get(first).map(|s| s.name.clone())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fix::fixes_at;
    use brink_db::ProjectDb;

    fn session_with(src: &str) -> ProjectDb {
        let mut session = ProjectDb::new();
        // `#fn(...)` is brink-dialect-only syntax (`fn_values::check` "runs
        // only under dialect = brink"); under the default `StrictInk` it is
        // extension syntax rejected as `E051`, never reaching E080/E081.
        session.set_analysis_options(brink_db::AnalysisOptions {
            dialect: brink_db::Dialect::Brink,
            ..session.analysis_options().clone()
        });
        session.set_file("test.ink", src.to_string());
        session
    }

    /// Apply a fix's edits to `src`. The logic under test is the fixer's;
    /// this only splices (single-file fixtures, spliced back to front).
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

    const HEAL: &str = "=== function heal(ref hp, amount) ===\n~ hp = hp + amount\n~ return hp\n\n";
    const HEAL2: &str =
        "=== function heal2(ref hp, ref mp) ===\n~ hp = hp + 1\n~ mp = mp + 1\n~ return hp\n\n";
    const PURE: &str = "=== function double(x) ===\n~ return x + x\n\n";

    // ── E081: remove extra argument(s) ──────────────────────────────

    #[test]
    fn offers_trim_for_over_binding() {
        let src = format!("{PURE}=== main ===\n~ temp f = #fn(double, 1, 2)\n-> DONE\n");
        let session = session_with(&src);
        let file = session.file_id("test.ink").expect("file id");
        let off = u32::try_from(src.find("2)").expect("cursor site")).expect("fits");
        let cx = FixCx::new(&session);
        let fixes = fixes_at(&cx, file, off);
        let titles: Vec<&String> = fixes.iter().map(|f| &f.title).collect();
        assert_eq!(fixes.len(), 1, "{titles:?}");
        assert_eq!(fixes[0].code, DiagnosticCode::E081);
        assert_eq!(fixes[0].applicability, Applicability::Suggested);
        assert_eq!(
            fixes[0].title,
            "Remove extra argument(s) — `double` declares 1 parameter(s)"
        );
        assert_eq!(
            applied(&src, &fixes[0]),
            format!("{PURE}=== main ===\n~ temp f = #fn(double, 1)\n-> DONE\n")
        );
    }

    #[test]
    fn trim_edit_reanalysis_clears_e081() {
        let src = format!("{PURE}=== main ===\n~ temp f = #fn(double, 1, 2)\n-> DONE\n");
        let session = session_with(&src);
        let file = session.file_id("test.ink").expect("file id");
        let off = u32::try_from(src.find("2)").expect("cursor site")).expect("fits");
        let cx = FixCx::new(&session);
        let fixes = fixes_at(&cx, file, off);
        assert_eq!(fixes.len(), 1);
        let patched = applied(&src, &fixes[0]);

        // Prove the resulting source actually passes analysis (the E079-E081
        // house rule): re-run the same per-file diagnostics pass the offer
        // gated on and confirm E081 is gone — and that the fix landed in a
        // project that actually parses `#fn(...)` at all (Brink dialect),
        // not vacuously passing because E051 (extension syntax) ate the
        // diagnostic surface first.
        let after = session_with(&patched);
        let file = after.file_id("test.ink").expect("file id");
        let diags = after.diagnostics(file).expect("diagnostics");
        assert!(
            diags.iter().all(|d| d.code != DiagnosticCode::E081),
            "{diags:?}"
        );
    }

    #[test]
    fn no_trim_edit_when_closing_paren_is_missing() {
        // Unterminated `#fn(...)` — parser error-recovery (`p.expect
        // (R_PAREN)` without a `)` to consume) leaves the FN_LITERAL node
        // without ever bumping an `R_PAREN` token, so its `text_range().
        // end()` does not land on a `)` byte. Splicing at `end() - 1` would
        // silently fuse the "2" argument with the newline that actually
        // follows the node instead of failing safe.
        let src = format!("{PURE}=== main ===\n~ temp f = #fn(double, 1, 2\n-> DONE\n");
        let session = session_with(&src);
        let file = session.file_id("test.ink").expect("file id");
        let diags = session.diagnostics(file).expect("diagnostics");
        let e081 = diags.iter().find(|d| d.code == DiagnosticCode::E081);
        assert!(
            e081.is_some(),
            "fixture must still carry an E081 to fix: {diags:?}"
        );
        let cx = FixCx::new(&session);
        assert!(
            TrimFnLiteralArgsFixer
                .fixes(&cx, e081.expect("just asserted above"))
                .is_empty()
        );
    }

    #[test]
    fn no_trim_offer_when_binding_is_exact() {
        let src = format!("{PURE}=== main ===\n~ temp f = #fn(double, 1)\n-> DONE\n");
        let session = session_with(&src);
        let file = session.file_id("test.ink").expect("file id");
        let off = u32::try_from(src.find("1)").expect("cursor site")).expect("fits");
        let cx = FixCx::new(&session);
        assert!(fixes_at(&cx, file, off).is_empty());
    }

    // ── E080: bind ref argument(s) ───────────────────────────────────

    #[test]
    fn offers_bind_for_unbound_ref_param_with_matching_var() {
        let src = format!("{HEAL}VAR hp = 10\n=== main ===\n~ temp f = #fn(heal)\n-> DONE\n");
        let session = session_with(&src);
        let file = session.file_id("test.ink").expect("file id");
        let off = u32::try_from(src.find("#fn(heal)").expect("site") + 5).expect("fits");
        let cx = FixCx::new(&session);
        let fixes = fixes_at(&cx, file, off);
        let titles: Vec<&String> = fixes.iter().map(|f| &f.title).collect();
        assert_eq!(fixes.len(), 1, "{titles:?}");
        assert_eq!(fixes[0].code, DiagnosticCode::E080);
        assert_eq!(fixes[0].title, "Bind `hp` as the ref argument for `heal`");
        assert_eq!(
            applied(&src, &fixes[0]),
            format!("{HEAL}VAR hp = 10\n=== main ===\n~ temp f = #fn(heal, hp)\n-> DONE\n")
        );
    }

    #[test]
    fn bind_edit_reanalysis_clears_e080() {
        let src = format!("{HEAL}VAR hp = 10\n=== main ===\n~ temp f = #fn(heal)\n-> DONE\n");
        let session = session_with(&src);
        let file = session.file_id("test.ink").expect("file id");
        let off = u32::try_from(src.find("#fn(heal)").expect("site") + 5).expect("fits");
        let cx = FixCx::new(&session);
        let fixes = fixes_at(&cx, file, off);
        assert_eq!(fixes.len(), 1);
        let patched = applied(&src, &fixes[0]);

        let after = session_with(&patched);
        let file = after.file_id("test.ink").expect("file id");
        let diags = after.diagnostics(file).expect("diagnostics");
        assert!(
            diags.iter().all(|d| d.code != DiagnosticCode::E080),
            "{diags:?}"
        );
    }

    /// Two unbound `ref` params means two `E080` diagnostics on the same
    /// literal, and the fixer's one edit binds both — so the menu must show
    /// the entry once, not twice (`fixes_at`'s identical-fix collapse).
    #[test]
    fn binds_multiple_trailing_ref_params_in_one_shot() {
        let src = format!(
            "{HEAL2}VAR hp = 10\nVAR mp = 5\n=== main ===\n~ temp f = #fn(heal2)\n-> DONE\n"
        );
        let session = session_with(&src);
        let file = session.file_id("test.ink").expect("file id");
        let off = u32::try_from(src.find("#fn(heal2)").expect("site") + 5).expect("fits");
        let diags = session.diagnostics(file).expect("diagnostics");
        assert_eq!(
            diags
                .iter()
                .filter(|d| d.code == DiagnosticCode::E080)
                .count(),
            2,
            "fixture must carry one E080 per unbound ref param: {diags:?}"
        );
        let cx = FixCx::new(&session);
        let fixes = fixes_at(&cx, file, off);
        assert_eq!(fixes.len(), 1, "identical fixes collapse into one entry");
        assert_eq!(
            fixes[0].title,
            "Bind `hp`, `mp` as the ref arguments for `heal2`"
        );
        let patched = applied(&src, &fixes[0]);
        assert_eq!(
            patched,
            format!(
                "{HEAL2}VAR hp = 10\nVAR mp = 5\n=== main ===\n~ temp f = #fn(heal2, hp, mp)\n-> DONE\n"
            )
        );

        let after = session_with(&patched);
        let file = after.file_id("test.ink").expect("file id");
        let diags = after.diagnostics(file).expect("diagnostics");
        assert!(
            diags.iter().all(|d| d.code != DiagnosticCode::E080),
            "{diags:?}"
        );
    }

    #[test]
    fn no_bind_offer_when_no_matching_var_in_scope() {
        // `heal`'s ref param is `hp`, but no `VAR hp` exists — nothing safe
        // to bind, so the fix must not be offered.
        let src = format!("{HEAL}=== main ===\n~ temp f = #fn(heal)\n-> DONE\n");
        let session = session_with(&src);
        let file = session.file_id("test.ink").expect("file id");
        let off = u32::try_from(src.find("#fn(heal)").expect("site") + 5).expect("fits");
        let cx = FixCx::new(&session);
        assert!(fixes_at(&cx, file, off).is_empty());
    }

    #[test]
    fn no_bind_offer_when_an_already_bound_ref_arg_has_its_own_e080() {
        // `heal2`'s first ref param (`hp`) is bound to `t`, a temp — not a
        // durable cell, so it carries its own E080. The second ref param
        // (`mp`) is unbound and has a matching `VAR mp` in scope, so in
        // isolation the span-fill logic would happily offer "bind `mp`" —
        // but applying that fix would still leave `hp`'s E080 behind,
        // contradicting the "always leaves the call fully bound" guarantee.
        // No fix must be offered at all.
        let src = "=== function heal2(ref hp, ref mp) ===\n~ hp = hp + 1\n~ mp = mp + 1\n\
                   ~ return hp\n\nVAR mp = 5\n=== main ===\n~ temp t = 1\n\
                   ~ temp f = #fn(heal2, t)\n-> DONE\n"
            .to_owned();
        let session = session_with(&src);
        let file = session.file_id("test.ink").expect("file id");
        let diags = session.diagnostics(file).expect("diagnostics");
        assert!(
            diags.iter().any(|d| d.code == DiagnosticCode::E080),
            "fixture must actually carry an E080 on the bound `t` arg: {diags:?}"
        );
        let off = u32::try_from(src.find("#fn(heal2").expect("site") + 5).expect("fits");
        let cx = FixCx::new(&session);
        assert!(fixes_at(&cx, file, off).is_empty());
    }

    #[test]
    fn no_bind_offer_when_var_name_is_ambiguous() {
        // Two files each declare their own `#@module` with a global `VAR
        // hp`. Under M-2d cross-declared-module coexistence (issue #790,
        // `brink_analyzer::manifest::
        // cross_declared_module_duplicate_coexists_under_brink`) both
        // survive in the index as genuinely distinct `SymbolKind::Variable`
        // entries sharing the bare name `hp` — `matching_global_var` cannot
        // pick one, so no fix.
        //
        // Two files declaring `VAR hp` under the *same* (undeclared) module
        // do NOT reach this path: `symbol_index_with_modules` hashes an
        // undeclared module's names bare, so the two `hp`s collide as the
        // *same* `DefinitionId` (one duplicate-declaration diagnostic, one
        // surviving index entry) rather than genuinely two entries to
        // disambiguate between — that fixture does not exercise this guard
        // at all, it degenerates to `no_bind_offer_when_no_matching_var_in_
        // scope`'s single-entry case.
        //
        // `a.ink`'s `VAR hp` is also required in its own right: the `ref
        // hp` parameter inside `HEAL` is indexed as `SymbolKind::Param`,
        // which `matching_global_var`'s `SymbolKind::Variable` filter
        // discards, so `HEAL` alone never contributes to the ambiguity.
        let mut session = ProjectDb::new();
        session.set_analysis_options(brink_db::AnalysisOptions {
            dialect: brink_db::Dialect::Brink,
            ..brink_db::AnalysisOptions::default()
        });
        let a = format!(
            "#@module(a)\n{HEAL}VAR hp = 10\n=== main ===\n~ temp f = #fn(heal)\n-> DONE\n"
        );
        let b = "#@module(b)\nVAR hp = 1\n-> END\n".to_owned();
        session.set_file("a.ink", a.clone());
        session.set_file("b.ink", b.clone());
        session.set_file("a.ink", a.clone());
        session.set_file("b.ink", b);
        let file = session.file_id("a.ink").expect("file id");
        let off = u32::try_from(a.find("#fn(heal)").expect("site") + 5).expect("fits");
        let cx = FixCx::new(&session);
        assert!(fixes_at(&cx, file, off).is_empty());
    }

    #[test]
    fn no_offer_where_there_is_no_diagnostic() {
        let src = format!("{PURE}=== main ===\n~ temp f = #fn(double, 1)\n-> DONE\n");
        let session = session_with(&src);
        let file = session.file_id("test.ink").expect("file id");
        let off = u32::try_from(src.find("double").expect("site")).expect("fits");
        let cx = FixCx::new(&session);
        assert!(fixes_at(&cx, file, off).is_empty());
    }

    /// `#fn(...)` in a `.brink` file has no native spelling, so the fixers
    /// have nothing to offer.
    #[test]
    fn native_file_gets_no_creation_site_fix() {
        let mut session = ProjectDb::new();
        session.set_analysis_options(brink_db::AnalysisOptions {
            dialect: brink_db::Dialect::Brink,
            ..brink_db::AnalysisOptions::default()
        });
        let src = "flow start() {\n  Hi\n}\n".to_owned();
        session.set_file("story.brink", src);
        let file = session.file_id("story.brink").expect("file id");
        let cx = FixCx::new(&session);
        let d = Diagnostic {
            file,
            range: rowan::TextRange::empty(0.into()),
            message: String::new(),
            code: DiagnosticCode::E081,
        };
        assert!(TrimFnLiteralArgsFixer.fixes(&cx, &d).is_empty());
        let d = Diagnostic {
            code: DiagnosticCode::E080,
            ..d
        };
        assert!(BindRefArgsFixer.fixes(&cx, &d).is_empty());
    }
}
