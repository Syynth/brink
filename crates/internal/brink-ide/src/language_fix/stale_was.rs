//! The fix for a `#@was` with the current name (`E095`), as an editor sees it.

use super::*;
use crate::fix::fixes_at;
use crate::session::IdeSession;

fn session_with(path: &str, src: &str) -> IdeSession {
    let mut session = IdeSession::new();
    session.set_language_dialect(brink_db::Dialect::Brink);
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

fn one_fix_at(session: &IdeSession, path: &str, needle: &str, src: &str) -> Fix {
    let file = session.file_id(path).expect("file id");
    let off = u32::try_from(src.find(needle).expect("cursor site")).expect("fits");
    let cx = FixCx::new(session.db());
    let mut fixes = fixes_at(&cx, file, off);
    assert_eq!(
        fixes.len(),
        1,
        "{:?}",
        fixes.iter().map(|f| &f.title).collect::<Vec<_>>()
    );
    let fix = fixes.remove(0);
    assert_eq!(fix.code, DiagnosticCode::E095);
    assert_eq!(fix.applicability, Applicability::Safe);
    fix
}

fn assert_clears_e095(path: &str, patched: &str) {
    let after = session_with(path, patched);
    let file = after.file_id(path).expect("file id");
    let diags = after.db().diagnostics(file).expect("diagnostics");
    assert!(
        diags.iter().all(|d| d.code != DiagnosticCode::E095),
        "{diags:?}"
    );
}

// ── knot ─────────────────────────────────────────────────────────

#[test]
fn knot_self_alias_is_removed() {
    let src = "=== greet ===\n#@was(greet)\nHello!\n-> DONE\n";
    let session = session_with("test.ink", src);
    let fix = one_fix_at(&session, "test.ink", "#@was(greet)", src);
    let patched = applied(src, &fix);
    assert_eq!(patched, "=== greet ===\nHello!\n-> DONE\n");
    assert_clears_e095("test.ink", &patched);
}

// ── top-level stitch ─────────────────────────────────────────────

#[test]
fn top_level_stitch_self_alias_is_removed() {
    let src = "= greet\n#@was(greet)\nHello!\n-> DONE\n";
    let session = session_with("test.ink", src);
    let fix = one_fix_at(&session, "test.ink", "#@was(greet)", src);
    let patched = applied(src, &fix);
    assert_eq!(patched, "= greet\nHello!\n-> DONE\n");
    assert_clears_e095("test.ink", &patched);
}

// ── nested stitch (qualified against the enclosing knot) ─────────

#[test]
fn nested_stitch_self_alias_is_removed() {
    // `was_from_directives` on a nested stitch qualifies the bare old
    // name against the enclosing knot before comparing
    // (`stitch.rs`'s own doc: "the enclosing knot isn't being
    // renamed") — `#@was(inner)` under `knot.inner` self-aliases even
    // though the tag names only the bare stitch name.
    let src = "=== knot ===\n-> inner\n= inner\n#@was(inner)\nHello!\n-> DONE\n";
    let session = session_with("test.ink", src);
    let fix = one_fix_at(&session, "test.ink", "#@was(inner)", src);
    let patched = applied(src, &fix);
    assert_eq!(
        patched,
        "=== knot ===\n-> inner\n= inner\nHello!\n-> DONE\n"
    );
    assert_clears_e095("test.ink", &patched);
}

// ── VAR ──────────────────────────────────────────────────────────

#[test]
fn var_self_alias_is_removed() {
    let src = "#@was(score)\nVAR score = 0\nHello.\n-> DONE\n";
    let session = session_with("test.ink", src);
    let fix = one_fix_at(&session, "test.ink", "#@was(score)", src);
    let patched = applied(src, &fix);
    assert_eq!(patched, "VAR score = 0\nHello.\n-> DONE\n");
    assert_clears_e095("test.ink", &patched);
}

// ── CONST ────────────────────────────────────────────────────────

#[test]
fn const_self_alias_is_removed() {
    let src = "#@was(limit)\nCONST limit = 5\nHello.\n-> DONE\n";
    let session = session_with("test.ink", src);
    let fix = one_fix_at(&session, "test.ink", "#@was(limit)", src);
    let patched = applied(src, &fix);
    assert_eq!(patched, "CONST limit = 5\nHello.\n-> DONE\n");
    assert_clears_e095("test.ink", &patched);
}

// ── LIST ─────────────────────────────────────────────────────────

#[test]
fn list_self_alias_is_removed() {
    let src = "#@was(colors)\nLIST colors = red, green, blue\nHello.\n-> DONE\n";
    let session = session_with("test.ink", src);
    let fix = one_fix_at(&session, "test.ink", "#@was(colors)", src);
    let patched = applied(src, &fix);
    assert_eq!(patched, "LIST colors = red, green, blue\nHello.\n-> DONE\n");
    assert_clears_e095("test.ink", &patched);
}

// ── EXTERNAL ─────────────────────────────────────────────────────

#[test]
fn external_self_alias_is_removed() {
    let src = "#@was(shout)\nEXTERNAL shout(msg)\nHello.\n-> DONE\n";
    let session = session_with("test.ink", src);
    let fix = one_fix_at(&session, "test.ink", "#@was(shout)", src);
    let patched = applied(src, &fix);
    assert_eq!(patched, "EXTERNAL shout(msg)\nHello.\n-> DONE\n");
    assert_clears_e095("test.ink", &patched);
}

// ── file-level module rename record ──────────────────────────────

#[test]
fn file_module_self_alias_is_removed() {
    let src = "#@module(town)\n#@was(town)\nHello.\n-> DONE\n";
    let session = session_with("test.ink", src);
    let fix = one_fix_at(&session, "test.ink", "#@was(town)", src);
    let patched = applied(src, &fix);
    assert_eq!(patched, "#@module(town)\nHello.\n-> DONE\n");
    assert_clears_e095("test.ink", &patched);
}

// ── a `#@was` naming a genuinely different old name is untouched ──

#[test]
fn a_was_naming_a_different_old_name_raises_no_e095_and_offers_no_fix() {
    let src = "=== greet ===\n#@was(oldGreet)\nHello!\n-> DONE\n";
    let session = session_with("test.ink", src);
    let file = session.file_id("test.ink").expect("file id");
    let diags = session.db().diagnostics(file).expect("diagnostics");
    assert!(
        diags.iter().all(|d| d.code != DiagnosticCode::E095),
        "a different old name must not raise E095: {diags:?}"
    );
}

// ── review-narrowing refusals ─────────────────────────────────────

#[test]
fn no_fix_on_the_native_surface() {
    // `E095` never fires on `.brink` — proven here by calling the fixer directly
    // against a native file id rather than relying on the diagnostic
    // never existing, so a future change that somehow raised E095 on a
    // native file could not silently earn an unsafe fix.
    let mut session = IdeSession::new();
    session.set_language_dialect(brink_db::Dialect::Brink);
    let src = "flow greet() {\n  Hello!\n  -> END\n}\n";
    session.update_source("test.brink", src.to_string());
    session.update_and_analyze("test.brink", src.to_string());
    let file = session.file_id("test.brink").expect("file id");
    let cx = FixCx::new(session.db());
    let fake = Diagnostic {
        file,
        range: rowan::TextRange::new(0.into(), 4.into()),
        message: DiagnosticCode::E095.title().to_owned(),
        code: DiagnosticCode::E095,
    };
    assert!(
        LanguageFixer(DiagnosticCode::E095)
            .fixes(&cx, &fake)
            .is_empty()
    );
}

#[test]
fn no_fix_when_the_diagnostic_range_matches_no_tag_line() {
    // A stale/mismatched range (no `TAG_LINE` at all carries it) must
    // not fall back to guessing a span: the fixer offers
    // nothing.
    let src = "=== greet ===\n#@was(greet)\nHello!\n-> DONE\n";
    let session = session_with("test.ink", src);
    let file = session.file_id("test.ink").expect("file id");
    let cx = FixCx::new(session.db());
    let fake = Diagnostic {
        file,
        range: rowan::TextRange::new(0.into(), 1.into()),
        message: DiagnosticCode::E095.title().to_owned(),
        code: DiagnosticCode::E095,
    };
    assert!(
        LanguageFixer(DiagnosticCode::E095)
            .fixes(&cx, &fake)
            .is_empty()
    );
}

/// Assert `fixes_at` offers nothing for the diagnostic covering `needle`
/// — the negative counterpart of `one_fix_at`, for the review-narrowing
/// refusals below.
fn no_fixes_at(session: &IdeSession, path: &str, needle: &str, src: &str) {
    let file = session.file_id(path).expect("file id");
    let off = u32::try_from(src.find(needle).expect("cursor site")).expect("fits");
    let cx = FixCx::new(session.db());
    let fixes = fixes_at(&cx, file, off);
    assert!(
        fixes.is_empty(),
        "{:?}",
        fixes.iter().map(|f| &f.title).collect::<Vec<_>>()
    );
}

#[test]
fn no_fix_when_the_module_self_alias_line_also_feeds_a_differently_named_declaration() {
    // #3425 review finding 1(A): `#@was(town)` self-aliases the file's
    // `#@module(town)` — E095 fires at the module level — but the very
    // same physical line is ALSO read by `VAR gold`'s own
    // `directives_before` lookback as a live `town -> gold` rename.
    // Deleting the line would drop that declaration's real
    // `AliasEntry`, not just the redundant module-level self-alias.
    let src = "#@module(town)\n#@was(town)\nVAR gold = 0\nHello.\n-> DONE\n";
    let session = session_with("test.ink", src);
    let file = session.file_id("test.ink").expect("file id");
    let diags = session.db().diagnostics(file).expect("diagnostics");
    assert!(
        diags.iter().any(|d| d.code == DiagnosticCode::E095),
        "{diags:?}"
    );
    no_fixes_at(&session, "test.ink", "#@was(town)", src);
}

#[test]
fn no_fix_when_the_declaration_self_alias_line_also_feeds_a_differently_named_module() {
    // Mirror shape (#3425 review finding 1(B)): `#@was(gold)`
    // self-aliases `VAR gold` — E095 fires at the declaration level —
    // but the file's `#@module(town)` reads the same physical line as
    // a live `gold -> town` module rename. Deleting the line would
    // drop the module's real `AliasEntry` instead.
    let src = "#@module(town)\n#@was(gold)\nVAR gold = 0\nHello.\n-> DONE\n";
    let session = session_with("test.ink", src);
    let file = session.file_id("test.ink").expect("file id");
    let diags = session.db().diagnostics(file).expect("diagnostics");
    assert!(
        diags.iter().any(|d| d.code == DiagnosticCode::E095),
        "{diags:?}"
    );
    no_fixes_at(&session, "test.ink", "#@was(gold)", src);
}

#[test]
fn no_fix_when_e095_is_raised_by_an_annotation_line() {
    // #3425 review finding 4: NS-A2's `@[was(name)]` annotation
    // spelling also self-aliases and raises E095
    // (`leading_body_directives` folds annotation lines into the same
    // `dirs` list `was_from_directives` reads, and that function never
    // checks `from_annotation`) — but an `ANNOTATION_LINE` is not a
    // `TAG_LINE`, so there is nothing to delete. Real
    // source through the actual pipeline, not only the synthetic `TextRange::new(0, 1)` case
    // above.
    let src = "=== greet ===\n@[was(greet)]\nHello!\n-> DONE\n";
    let session = session_with("test.ink", src);
    let file = session.file_id("test.ink").expect("file id");
    let diags = session.db().diagnostics(file).expect("diagnostics");
    assert!(
        diags.iter().any(|d| d.code == DiagnosticCode::E095),
        "{diags:?}"
    );
    no_fixes_at(&session, "test.ink", "@[was(greet)]", src);
}

#[test]
fn e095_reanalysis_clears_after_applying_the_offered_fix() {
    // End-to-end through `fixes_at` exactly like a real Problems-panel
    // click: offer, apply, reanalyze, diagnostic gone.
    let src = "#@was(hp)\nVAR hp = 10\nHello.\n-> DONE\n";
    let session = session_with("test.ink", src);
    let fix = one_fix_at(&session, "test.ink", "#@was(hp)", src);
    let patched = applied(src, &fix);
    assert_eq!(patched, "VAR hp = 10\nHello.\n-> DONE\n");
    assert_clears_e095("test.ink", &patched);
}
