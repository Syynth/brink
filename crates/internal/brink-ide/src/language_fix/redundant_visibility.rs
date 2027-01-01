//! The fix for a `#@public` or `#@private` that changes nothing (`E092`), as an editor sees it.

use super::*;
use crate::fix::fixes_at;
use crate::session::IdeSession;
use brink_ir::Visibility;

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

/// The `Visibility` the analyzer resolves for the symbol named `name` —
/// used to prove visibility resolution is unchanged by the fix, not just
/// that the diagnostic clears.
fn resolved_visibility(session: &IdeSession, name: &str) -> Visibility {
    let index = session.db().symbol_index();
    let ids = index.by_name.get(name);
    assert!(ids.is_some(), "no symbol named `{name}` in the index");
    let ids = ids.expect("just asserted above");
    assert_eq!(
        ids.len(),
        1,
        "expected exactly one symbol named `{name}`, got {ids:?}"
    );
    let info = index.symbols.get(&ids[0]);
    assert!(
        info.is_some(),
        "id in by_name but not in symbols: {:?}",
        ids[0]
    );
    info.expect("just asserted above").visibility
}

fn only_fix(fixes: &[Fix]) -> &Fix {
    assert_eq!(
        fixes.len(),
        1,
        "{:?}",
        fixes.iter().map(|f| &f.title).collect::<Vec<_>>()
    );
    assert_eq!(fixes[0].code, DiagnosticCode::E092);
    assert_eq!(fixes[0].applicability, Applicability::Safe);
    &fixes[0]
}

// ── VAR: `directives_before` attachment, undeclared module ──────────

#[test]
fn e092_ink_var_redundant_public_removes_the_whole_line() {
    let src =
        "#@public\nVAR score = 0\nHello, world.\n~ score = score + 1\nScore is {score}.\n-> DONE\n";
    let session = session_with(brink_db::Dialect::Brink, "test.ink", src);
    let file = session.file_id("test.ink").expect("file id");
    let off = u32::try_from(src.find("score").expect("cursor site")).expect("fits");
    let cx = FixCx::new(session.db());
    let fixes = fixes_at(&cx, file, off);
    let fix = only_fix(&fixes);
    assert_eq!(
        applied(src, fix),
        "VAR score = 0\nHello, world.\n~ score = score + 1\nScore is {score}.\n-> DONE\n"
    );
}

#[test]
fn e092_visibility_resolution_is_identical_before_and_after() {
    // Proves the fix does not merely clear the diagnostic — the
    // analyzer's *resolved* visibility for the definition (not just the
    // raw `#@public` mark) is the exact same value on both sides.
    let src = "#@public\nVAR score = 0\nHello, world.\n-> DONE\n";
    let before_session = session_with(brink_db::Dialect::Brink, "test.ink", src);
    let before_vis = resolved_visibility(&before_session, "score");
    assert_eq!(before_vis, Visibility::Public);

    let file = before_session.file_id("test.ink").expect("file id");
    let off = u32::try_from(src.find("score").expect("cursor site")).expect("fits");
    let cx = FixCx::new(before_session.db());
    let fixes = fixes_at(&cx, file, off);
    let fix = only_fix(&fixes);
    let patched = applied(src, fix);

    let after_session = session_with(brink_db::Dialect::Brink, "test.ink", &patched);
    let after_vis = resolved_visibility(&after_session, "score");
    assert_eq!(
        after_vis, before_vis,
        "resolved visibility must be identical before/after the fix"
    );
}

#[test]
fn e092_reanalysis_clears_the_diagnostic() {
    let src = "#@public\nVAR score = 0\nHello, world.\n-> DONE\n";
    let session = session_with(brink_db::Dialect::Brink, "test.ink", src);
    let file = session.file_id("test.ink").expect("file id");
    let off = u32::try_from(src.find("score").expect("cursor site")).expect("fits");
    let cx = FixCx::new(session.db());
    let fixes = fixes_at(&cx, file, off);
    let fix = only_fix(&fixes);
    let patched = applied(src, fix);

    let after = session_with(brink_db::Dialect::Brink, "test.ink", &patched);
    let after_file = after.file_id("test.ink").expect("file id");
    let diags = after.db().diagnostics(after_file).expect("diagnostics");
    assert!(
        diags.iter().all(|d| d.code != DiagnosticCode::E092),
        "{diags:?}"
    );
}

// ── CONST/EXTERNAL/STRUCT: same `directives_before` attachment ──────

#[test]
fn e092_ink_const_redundant_public_removes_the_whole_line() {
    let src = "#@public\nCONST SPEED = 3\nGo.\n-> DONE\n";
    let session = session_with(brink_db::Dialect::Brink, "test.ink", src);
    let file = session.file_id("test.ink").expect("file id");
    let off = u32::try_from(src.find("SPEED").expect("cursor site")).expect("fits");
    let cx = FixCx::new(session.db());
    let fixes = fixes_at(&cx, file, off);
    let fix = only_fix(&fixes);
    assert_eq!(applied(src, fix), "CONST SPEED = 3\nGo.\n-> DONE\n");
}

#[test]
fn e092_ink_external_redundant_public_removes_the_whole_line() {
    let src = "#@public\nEXTERNAL ping()\nHi.\n-> DONE\n";
    let session = session_with(brink_db::Dialect::Brink, "test.ink", src);
    let file = session.file_id("test.ink").expect("file id");
    let off = u32::try_from(src.find("ping").expect("cursor site")).expect("fits");
    let cx = FixCx::new(session.db());
    let fixes = fixes_at(&cx, file, off);
    let fix = only_fix(&fixes);
    assert_eq!(applied(src, fix), "EXTERNAL ping()\nHi.\n-> DONE\n");
}

// ── KNOT: `leading_body_directives` attachment, declared module ─────

#[test]
fn e092_ink_knot_redundant_private_in_declared_module_removes_the_whole_line() {
    // A declared module defaults Private (`docs/modules-spec.md` §4), so
    // an explicit `#@private` on a knot in this file is redundant —
    // mirrors `brink_db::db`'s own
    // `redundant_private_in_declared_module_is_e092` end-to-end test.
    let src = "#@module(quest)\n=== ambush ===\n#@private\nHi\n-> DONE\n";
    let session = session_with(brink_db::Dialect::Brink, "test.ink", src);
    let file = session.file_id("test.ink").expect("file id");
    let off = u32::try_from(src.find("ambush").expect("cursor site")).expect("fits");
    let cx = FixCx::new(session.db());
    let fixes = fixes_at(&cx, file, off);
    let fix = only_fix(&fixes);
    assert_eq!(
        applied(src, fix),
        "#@module(quest)\n=== ambush ===\nHi\n-> DONE\n"
    );
}

#[test]
fn e092_ink_knot_reanalysis_clears_the_diagnostic() {
    let src = "#@module(quest)\n=== ambush ===\n#@private\nHi\n-> DONE\n";
    let session = session_with(brink_db::Dialect::Brink, "test.ink", src);
    let file = session.file_id("test.ink").expect("file id");
    let off = u32::try_from(src.find("ambush").expect("cursor site")).expect("fits");
    let cx = FixCx::new(session.db());
    let fixes = fixes_at(&cx, file, off);
    let fix = only_fix(&fixes);
    let patched = applied(src, fix);

    let after = session_with(brink_db::Dialect::Brink, "test.ink", &patched);
    let after_file = after.file_id("test.ink").expect("file id");
    let diags = after.db().diagnostics(after_file).expect("diagnostics");
    assert!(
        diags.iter().all(|d| d.code != DiagnosticCode::E092),
        "{diags:?}"
    );
    let parse = brink_syntax::parse(&patched);
    assert!(parse.errors().is_empty(), "{:?}", parse.errors());
}

// ── STITCH: `leading_body_directives` on a nested body ───────────────

#[test]
fn e092_ink_stitch_redundant_public_removes_the_whole_line() {
    let src = "=== town ===\nHi\n= market\n#@public\nStalls.\n-> DONE\n";
    let session = session_with(brink_db::Dialect::Brink, "test.ink", src);
    let file = session.file_id("test.ink").expect("file id");
    let off = u32::try_from(src.find("market").expect("cursor site")).expect("fits");
    let cx = FixCx::new(session.db());
    let fixes = fixes_at(&cx, file, off);
    let fix = only_fix(&fixes);
    assert_eq!(
        applied(src, fix),
        "=== town ===\nHi\n= market\nStalls.\n-> DONE\n"
    );
}

// ── narrowing: native has no tag to remove ──────────────────────────

#[test]
fn e092_native_no_fix_regardless_of_dispatch() {
    // A native `.brink` file's module is always `declared`
    // (`brink_db::queries::module_map_query`'s own doc: "marked
    // `declared` so it always qualifies `DefinitionId`"), so the
    // declared-module default is always `Private` and native's own
    // `pub` mark (`Some(VisibilityMark::Public)`, the only non-`None`
    // mark native lowering ever produces) is never redundant there in
    // practice — `E092` cannot currently fire on a native file at all.
    // This test is defense-in-depth against `crate::fix::fixes_for`'s
    // dispatch, which is keyed only on `d.code` and does not itself
    // guarantee that the file is one the fix is for.
    let src = "pub var score = 0\nflow main() {\n  Hello\n  -> END\n}\n";
    let session = session_with(brink_db::Dialect::Brink, "test.brink", src);
    let file = session.file_id("test.brink").expect("file id");
    assert!(
        session
            .db()
            .diagnostics(file)
            .expect("diagnostics")
            .iter()
            .all(|d| d.code != DiagnosticCode::E092),
        "native `pub` is not redundant here — declared defaults Private"
    );
    assert!(session.db().is_native(file));

    let off = u32::try_from(src.find("score").expect("cursor site")).expect("fits");
    let name_range = {
        let index = session.db().symbol_index();
        let id = index.by_name.get("score").expect("declared")[0];
        index.symbols.get(&id).expect("info").range
    };
    assert!(name_range.contains_inclusive(off.into()));
    let d = Diagnostic {
        file,
        range: name_range,
        message: DiagnosticCode::E092.title().to_owned(),
        code: DiagnosticCode::E092,
    };
    let cx = FixCx::new(session.db());
    assert!(crate::fix::fixes_for(&cx, &d).is_empty());
}

// ── narrowing: two visibility directives is a conflict, not a target ──

#[test]
fn e092_no_fix_when_two_visibility_directives_stack() {
    // `#@public` then `#@private` immediately above the same VAR is
    // itself a conflict (`E093` on the second one);
    // `visibility_from_directives` keeps the *first* occurrence
    // (`Public`) as `chosen`, which — undeclared module, default
    // Public — is also redundant, so `E092` fires too. This fixer
    // declines rather than guess which line the diagnostic means.
    let src = "#@public\n#@private\nVAR score = 0\nHello.\n-> DONE\n";
    let session = session_with(brink_db::Dialect::Brink, "test.ink", src);
    let file = session.file_id("test.ink").expect("file id");
    let diags = session.db().diagnostics(file).expect("diagnostics");
    assert!(
        diags.iter().any(|d| d.code == DiagnosticCode::E092),
        "fixture must actually raise E092: {diags:?}"
    );
    let off = u32::try_from(src.find("score").expect("cursor site")).expect("fits");
    let cx = FixCx::new(session.db());
    assert!(fixes_at(&cx, file, off).is_empty());
}

// ── a non-redundant visibility directive offers nothing ──────────────

#[test]
fn e092_no_offer_when_the_directive_is_not_redundant() {
    let src = "#@private\nVAR secret = 0\nHello.\n-> DONE\n";
    let session = session_with(brink_db::Dialect::Brink, "test.ink", src);
    let file = session.file_id("test.ink").expect("file id");
    let diags = session.db().diagnostics(file).expect("diagnostics");
    assert!(
        diags.iter().all(|d| d.code != DiagnosticCode::E092),
        "{diags:?}"
    );
    let off = u32::try_from(src.find("secret").expect("cursor site")).expect("fits");
    let cx = FixCx::new(session.db());
    assert!(fixes_at(&cx, file, off).is_empty());
}

// ── narrowing: an `@[public]`/`@[private]` annotation shares the same
// ── directive list a `#@public`/`#@private` tag line resolves against
// ── (`leading_body_directives` collects both, `visibility_from_directives`
// ── matches by name alone) — adversarial review of #3467 found the old
// ── mirror ignored `ANNOTATION_LINE` entirely, so it could offer a fix
// ── that changes the *resolved* visibility instead of preserving it.

#[test]
fn e092_tag_then_conflicting_annotation_declines() {
    // `#@public` (chosen — first, undeclared module default Public, so
    // redundant/E092) then `@[private]` (conflicts, E093). The old mirror
    // only saw the tag line (count 1) and offered to delete it — which
    // would leave `@[private]` as the sole surviving directive and flip
    // the resolved visibility to Private. Must decline instead.
    let src = "=== ambush ===\n#@public\n@[private]\nGotcha!\n-> DONE\n";
    let session = session_with(brink_db::Dialect::Brink, "test.ink", src);
    let file = session.file_id("test.ink").expect("file id");
    let diags = session.db().diagnostics(file).expect("diagnostics");
    assert!(
        diags.iter().any(|d| d.code == DiagnosticCode::E092),
        "fixture must actually raise E092: {diags:?}"
    );
    let off = u32::try_from(src.find("ambush").expect("cursor site")).expect("fits");
    let cx = FixCx::new(session.db());
    assert!(fixes_at(&cx, file, off).is_empty());
}

#[test]
fn e092_leading_annotation_then_tag_declines() {
    // `@[public]` (chosen — first) then `#@public` (conflicts, E093). The
    // old mirror ignored the annotation entirely, saw only one tag line,
    // and offered to delete it — which does not clear `E092` at all
    // (the annotation alone is still the redundant chosen mark).
    let src = "=== ambush ===\n@[public]\n#@public\nHi\n-> DONE\n";
    let session = session_with(brink_db::Dialect::Brink, "test.ink", src);
    let file = session.file_id("test.ink").expect("file id");
    let diags = session.db().diagnostics(file).expect("diagnostics");
    assert!(
        diags.iter().any(|d| d.code == DiagnosticCode::E092),
        "fixture must actually raise E092: {diags:?}"
    );
    let off = u32::try_from(src.find("ambush").expect("cursor site")).expect("fits");
    let cx = FixCx::new(session.db());
    assert!(fixes_at(&cx, file, off).is_empty());
}

#[test]
fn e092_bare_visibility_annotation_alone_declines() {
    // `@[public]` alone in the leading run is itself a redundant
    // override (undeclared module, default Public) — `E092` fires, but
    // this fixer's only edit shape is deleting a `#@…` tag line, so it
    // must decline rather than silently do nothing *and* claim a fix
    // exists. The old mirror skipped `ANNOTATION_LINE` unconditionally,
    // so `count` stayed 0 and it already declined here — this pins that
    // behaviour is preserved by the new annotation-aware counting.
    let src = "=== ambush ===\n@[public]\nHi\n-> DONE\n";
    let session = session_with(brink_db::Dialect::Brink, "test.ink", src);
    let file = session.file_id("test.ink").expect("file id");
    let diags = session.db().diagnostics(file).expect("diagnostics");
    assert!(
        diags.iter().any(|d| d.code == DiagnosticCode::E092),
        "fixture must actually raise E092: {diags:?}"
    );
    let off = u32::try_from(src.find("ambush").expect("cursor site")).expect("fits");
    let cx = FixCx::new(session.db());
    assert!(fixes_at(&cx, file, off).is_empty());
}

// ── narrowing: a leading-run tag line claimed by a following
// ── declaration belongs to that declaration, not the knot ────────────

#[test]
fn e092_knot_leading_run_excludes_a_tag_line_attached_to_a_following_var() {
    // Adversarial review of #3467: the old mirror counted every
    // visibility tag line in the leading run toward the knot's own
    // total, without excluding one a following `VAR`/`CONST`/`LIST`/
    // `EXTERNAL` claims via `attached_declaration` — so this fixture's
    // *first* `#@private` (the knot's own — the next significant
    // sibling is a plain `# roomtag` tag line, not the VAR, so it is
    // NOT excluded) and *second* `#@private` (claimed by `VAR score`,
    // directly adjacent) both counted, forcing a false decline via
    // count == 2 for the knot's own diagnostic.
    let src = "#@module(quest)\nStart {score}.\n-> ambush\n\n=== ambush ===\n#@private\n# roomtag\n#@private\nVAR score = 0\nHi\n-> DONE\n";
    let session = session_with(brink_db::Dialect::Brink, "test.ink", src);
    let file = session.file_id("test.ink").expect("file id");
    let diags = session.db().diagnostics(file).expect("diagnostics");
    let e092_count = diags
        .iter()
        .filter(|d| d.code == DiagnosticCode::E092)
        .count();
    assert_eq!(
        e092_count, 2,
        "expected E092 on both `ambush` and `score`: {diags:?}"
    );

    // `src.find("ambush")` would match the `-> ambush` divert first; the
    // knot header's own occurrence is the one after `=== `.
    let ambush_off = u32::try_from(src.find("=== ambush").expect("cursor site") + 4).expect("fits");
    let cx = FixCx::new(session.db());
    let fixes = fixes_at(&cx, file, ambush_off);
    let fix = only_fix(&fixes);
    // Deletes exactly the FIRST `#@private` — the knot's own — leaving
    // the second (`score`'s own) untouched.
    assert_eq!(
        applied(src, fix),
        "#@module(quest)\nStart {score}.\n-> ambush\n\n=== ambush ===\n# roomtag\n#@private\nVAR score = 0\nHi\n-> DONE\n"
    );
}

// ── nit: the deleted span also swallows the tag line's own leading
// ── indentation, so a fix on an indented directive doesn't leave stray
// ── whitespace glued to the following line ────────────────────────────

#[test]
fn e092_indented_tag_line_removes_its_own_leading_whitespace_too() {
    let src = "    #@public\nVAR score = 0\nHello, world.\n-> DONE\n";
    let session = session_with(brink_db::Dialect::Brink, "test.ink", src);
    let file = session.file_id("test.ink").expect("file id");
    let off = u32::try_from(src.find("score").expect("cursor site")).expect("fits");
    let cx = FixCx::new(session.db());
    let fixes = fixes_at(&cx, file, off);
    let fix = only_fix(&fixes);
    assert_eq!(applied(src, fix), "VAR score = 0\nHello, world.\n-> DONE\n");
}
