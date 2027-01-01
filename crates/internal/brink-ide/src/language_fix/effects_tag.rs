//! The fix for `#@effects(…)` (`E110`), as an editor sees it.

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

#[test]
fn e110_ink_rewrites_reads_clause_to_paren_annotation() {
    let src = "VAR mood = 5\n\n-> greet\n\n=== greet ===\n#@effects(reads: mood)\nMood is {mood}.\n-> END\n";
    let session = session_with("test.ink", src);
    let file = session.file_id("test.ink").expect("file id");
    let off = u32::try_from(src.find("#@effects").expect("cursor site")).expect("fits");
    let cx = FixCx::new(session.db());
    let fixes = fixes_at(&cx, file, off);
    assert_eq!(
        fixes.len(),
        1,
        "{:?}",
        fixes.iter().map(|f| &f.title).collect::<Vec<_>>()
    );
    assert_eq!(fixes[0].code, DiagnosticCode::E110);
    assert_eq!(fixes[0].applicability, Applicability::Safe);
    let patched = applied(src, &fixes[0]);
    assert_eq!(
        patched,
        "VAR mood = 5\n\n-> greet\n\n=== greet ===\n@[effects(reads(mood))]\nMood is {mood}.\n-> END\n"
    );
}

/// A comment after the directive stays; one inside it would be lost, so
/// there is no fix.
#[test]
fn e110_keeps_a_comment_after_the_directive() {
    let story = |line: &str| format!("-> greet\n\n=== greet ===\n{line}\nHi.\n-> END\n");
    for (line, fixed) in [
        ("#@effects(pure) // why", Some("@[effects(pure)] // why")),
        (
            "#@effects(pure) /* why */",
            Some("@[effects(pure)] /* why */"),
        ),
        ("#@effects(/* why */ pure)", None),
    ] {
        let src = story(line);
        let session = session_with("test.ink", &src);
        let file = session.file_id("test.ink").expect("file id");
        let off = u32::try_from(src.find("#@effects").expect("cursor site")).expect("fits");
        let fixes = fixes_at(&FixCx::new(session.db()), file, off);
        let patched = fixes.first().map(|fix| applied(&src, fix));
        assert_eq!(patched, fixed.map(story), "{line}");
    }
}

#[test]
fn e110_reanalysis_clears_the_diagnostic() {
    let src = "VAR mood = 5\n\n-> greet\n\n=== greet ===\n#@effects(reads: mood)\nMood is {mood}.\n-> END\n";
    let session = session_with("test.ink", src);
    let file = session.file_id("test.ink").expect("file id");
    let off = u32::try_from(src.find("#@effects").expect("cursor site")).expect("fits");
    let cx = FixCx::new(session.db());
    let fixes = fixes_at(&cx, file, off);
    assert_eq!(fixes.len(), 1);
    let patched = applied(src, &fixes[0]);

    let after = session_with("test.ink", &patched);
    let after_file = after.file_id("test.ink").expect("file id");
    let diags = after.db().diagnostics(after_file).expect("diagnostics");
    // Not just "no E110" — a wrong-grammar rewrite (e.g. the byte-copy
    // mistake `@[effects(reads: mood)]`)
    // would clear E110 and raise E101 in its place, and an
    // E110-only filter would not catch that. The rewritten source is a
    // real, equivalent assertion, so re-analysis must produce nothing
    // at all.
    assert!(diags.is_empty(), "{diags:?}");
}

/// A parsed [`brink_ir::EffectsAssertion`]'s comparable shape —
/// `{pure, silent, total, reads, writes, calls}`, deliberately excluding
/// `range` (a source-position field that necessarily differs between
/// the two spellings and carries no semantic weight).
fn effects_assertion_shape(
    a: &brink_ir::EffectsAssertion,
) -> (bool, bool, bool, Vec<String>, Vec<String>, Vec<String>) {
    (
        a.pure,
        a.silent,
        a.total,
        a.reads.clone(),
        a.writes.clone(),
        a.calls.clone(),
    )
}

/// The actual translation-identity proof: the HIR's own parsed
/// `#@effects`/`@[effects(…)]` assertion for `greet` is the identical
/// shape before and after, read off both sides through the real
/// production parsers (`brink_frontend_ink::directive::
/// parse_effects_clauses` for the legacy tag, the paren-clause
/// annotation parser for the rewrite) — not by trusting
/// the reading or the writing of it in isolation. A
/// bug in either — a wrong clause key, a dropped value, a flag hoisted
/// out of a clause's continuation — changes this comparison, unlike
/// `e110_fix_preserves_the_analyzers_inferred_effect_row` below, which
/// only reads the *inferred* row (computed from the body, never the
/// assertion) and would pass unchanged even for a wrong translation.
#[test]
fn e110_fix_preserves_the_parsed_assertion_shape() {
    let src = "VAR mood = 5\n\n-> greet\n\n=== greet ===\n#@effects(reads: mood)\nMood is {mood}.\n-> END\n";
    let before_session = session_with("test.ink", src);
    let before_file = before_session.file_id("test.ink").expect("file id");
    let off = u32::try_from(src.find("#@effects").expect("cursor site")).expect("fits");
    let cx = FixCx::new(before_session.db());
    let fixes = fixes_at(&cx, before_file, off);
    assert_eq!(fixes.len(), 1);
    let patched = applied(src, &fixes[0]);
    assert_ne!(patched, src, "the fix must actually change the source");

    let after_session = session_with("test.ink", &patched);
    let after_file = after_session.file_id("test.ink").expect("file id");

    let before_hir = before_session.db().hir(before_file).expect("hir before");
    let before_assertion = before_hir
        .knots
        .iter()
        .find(|k| k.name.text == "greet")
        .and_then(|k| k.effects_assertion.as_ref());
    assert!(
        before_assertion.is_some(),
        "greet has no assertion before the fix"
    );
    let before_assertion = before_assertion.expect("just asserted above");

    let after_hir = after_session.db().hir(after_file).expect("hir after");
    let after_assertion = after_hir
        .knots
        .iter()
        .find(|k| k.name.text == "greet")
        .and_then(|k| k.effects_assertion.as_ref());
    assert!(
        after_assertion.is_some(),
        "greet has no assertion after the fix"
    );
    let after_assertion = after_assertion.expect("just asserted above");

    assert_eq!(
        effects_assertion_shape(before_assertion),
        effects_assertion_shape(after_assertion),
        "the fixer's rewrite changed the parsed assertion"
    );
}

/// Closes the round trip through the real `@[effects(…)]` annotation
/// grammar for every argument shape — the fixer's own fixtures and the
/// tests above only ever exercise `reads: mood` and `pure`; the port's
/// unit tests above check the port against itself. This is the
/// highest-risk case in the mix: `reads: gold, silent` must render as
/// `reads(gold, silent)` (`silent` as a VALUE, continuing the open
/// `reads` clause — the documented legacy footgun), never hoisted to
/// the `silent` flag, which would silently change the assertion with
/// nothing else here to catch it. `reads: pure` is the flag-shaped-word
/// counterpart: `pure` as a bare clause value, not the `pure` flag.
#[test]
fn e110_round_trips_every_argument_shape_through_the_real_grammar() {
    let cases = [
        "pure",
        "silent, total",
        "reads: gold, hp",
        "writes: mood",
        "calls: Alarm",
        "silent, reads: gold",
        "reads: gold, silent",
        "reads: pure",
    ];
    for legacy_args in cases {
        let src = format!(
            "VAR gold = 1\nVAR hp = 1\nVAR mood = 1\nVAR pure = 1\nVAR silent = 1\nEXTERNAL Alarm()\n\n-> greet\n\n=== greet ===\n#@effects({legacy_args})\n-> END\n"
        );
        let before_session = session_with("test.ink", &src);
        let before_file = before_session.file_id("test.ink").expect("file id");
        let off = u32::try_from(src.find("#@effects").expect("cursor site")).expect("fits");
        let cx = FixCx::new(before_session.db());
        let fixes = fixes_at(&cx, before_file, off);
        assert_eq!(
            fixes.len(),
            1,
            "{legacy_args}: {:?}",
            fixes.iter().map(|f| &f.title).collect::<Vec<_>>()
        );
        let patched = applied(&src, &fixes[0]);
        assert_ne!(
            patched, src,
            "{legacy_args}: the fix must actually change the source"
        );

        let before_hir = before_session.db().hir(before_file).expect("hir before");
        let before_assertion = before_hir
            .knots
            .iter()
            .find(|k| k.name.text == "greet")
            .and_then(|k| k.effects_assertion.as_ref());
        assert!(
            before_assertion.is_some(),
            "{legacy_args}: greet has no assertion before the fix"
        );
        let before_shape = effects_assertion_shape(before_assertion.expect("just asserted above"));

        let after_session = session_with("test.ink", &patched);
        let after_file = after_session.file_id("test.ink").expect("file id");
        let diags = after_session
            .db()
            .diagnostics(after_file)
            .expect("diagnostics");
        assert!(diags.is_empty(), "{legacy_args}: {diags:?}");

        let after_hir = after_session.db().hir(after_file).expect("hir after");
        let after_assertion = after_hir
            .knots
            .iter()
            .find(|k| k.name.text == "greet")
            .and_then(|k| k.effects_assertion.as_ref());
        assert!(
            after_assertion.is_some(),
            "{legacy_args}: greet has no assertion after the fix"
        );
        let after_shape = effects_assertion_shape(after_assertion.expect("just asserted above"));

        assert_eq!(
            before_shape, after_shape,
            "{legacy_args}: the fix changed the parsed assertion"
        );
    }
}

/// The analyzer's own inferred effect row for `greet` is byte-identical
/// before and after — re-analysis proceeds and resolves the same
/// definition after the rewrite. This is a weaker, complementary check
/// to `e110_fix_preserves_the_parsed_assertion_shape` above: the
/// inferred row is computed from the definition's *body*, never its
/// assertion, so it would stay unchanged even if the fixer emitted a
/// wrong or empty assertion — it does not, on its own, prove the
/// translation is correct. `EffectRowView` is used (not the raw
/// `EffectRow`) because it name-resolves atoms and is independent of
/// `DefinitionId`-allocation order across the two separate compilations
/// (its own doc: "exactly what `effects-diff` needs to compare two
/// builds without spurious churn").
#[test]
fn e110_fix_preserves_the_analyzers_inferred_effect_row() {
    let src = "VAR mood = 5\n\n-> greet\n\n=== greet ===\n#@effects(reads: mood)\nMood is {mood}.\n-> END\n";
    let before_session = session_with("test.ink", src);
    let before_file = before_session.file_id("test.ink").expect("file id");
    let off = u32::try_from(src.find("#@effects").expect("cursor site")).expect("fits");
    let cx = FixCx::new(before_session.db());
    let fixes = fixes_at(&cx, before_file, off);
    assert_eq!(fixes.len(), 1);
    let patched = applied(src, &fixes[0]);
    assert_ne!(patched, src, "the fix must actually change the source");

    let after_session = session_with("test.ink", &patched);
    let after_file = after_session.file_id("test.ink").expect("file id");

    let before_index = before_session.db().symbol_index();
    let before_def = before_index
        .symbols
        .values()
        .find(|s| s.name == "greet" && s.kind == brink_ir::SymbolKind::Knot)
        .expect("greet is a known knot")
        .id;
    let before_row = before_session
        .db()
        .effects(before_def)
        .expect("greet has an inferred effect row before the fix");
    let before_view = crate::effects::EffectRowView::from_row(&before_row, &before_index);

    let after_index = after_session.db().symbol_index();
    let after_def = after_index
        .symbols
        .values()
        .find(|s| s.name == "greet" && s.kind == brink_ir::SymbolKind::Knot)
        .expect("greet is still a known knot")
        .id;
    let after_row = after_session
        .db()
        .effects(after_def)
        .expect("greet has an inferred effect row after the fix");
    let after_view = crate::effects::EffectRowView::from_row(&after_row, &after_index);

    assert_eq!(
        before_view, after_view,
        "the fix changed greet's inferred effect row"
    );
    assert!(
        after_index
            .symbols
            .get(&after_def)
            .is_some_and(|s| s.file == after_file),
        "sanity: the resolved def is in the file just analyzed"
    );
}

#[test]
fn e110_ink_stitch_leading_run_rewrites_too() {
    // `E176`'s own sibling coverage rule: check the structurally
    // parallel shape (stitch, not just knot) rather than assuming it
    // behaves the same — `effects_assertion_from_directives` is called
    // separately from `brink_frontend_ink::structure::stitch`.
    let src = "-> greet.hello\n\n=== greet ===\n= hello\n#@effects(pure)\nHi!\n-> END\n";
    let session = session_with("test.ink", src);
    let file = session.file_id("test.ink").expect("file id");
    let off = u32::try_from(src.find("#@effects").expect("cursor site")).expect("fits");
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
        "-> greet.hello\n\n=== greet ===\n= hello\n@[effects(pure)]\nHi!\n-> END\n"
    );

    let after = session_with("test.ink", &patched);
    let after_file = after.file_id("test.ink").expect("file id");
    let diags = after.db().diagnostics(after_file).expect("diagnostics");
    assert!(
        diags.iter().all(|d| d.code != DiagnosticCode::E110),
        "{diags:?}"
    );
}

#[test]
fn e110_ink_top_level_stitch_rewrites_too() {
    // `effects_assertion_from_directives`'s third call site: a top-level `= name` stitch is
    // promoted to a `Knot` by `lower_top_level_stitch`, distinct from
    // both the knot-header shape above and the nested-stitch shape
    // just above this one.
    let src = "VAR mood = 5\n\n= fire\n#@effects(reads: mood)\nHi!\n-> END\n";
    let session = session_with("test.ink", src);
    let file = session.file_id("test.ink").expect("file id");
    let off = u32::try_from(src.find("#@effects").expect("cursor site")).expect("fits");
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
        "VAR mood = 5\n\n= fire\n@[effects(reads(mood))]\nHi!\n-> END\n"
    );

    let after = session_with("test.ink", &patched);
    let after_file = after.file_id("test.ink").expect("file id");
    let diags = after.db().diagnostics(after_file).expect("diagnostics");
    assert!(
        diags.iter().all(|d| d.code != DiagnosticCode::E110),
        "{diags:?}"
    );
}

// ── narrowing: shapes this fixer must refuse ─────────────────────────

#[test]
fn e110_no_fix_for_a_malformed_clause() {
    // `bogus` is not a recognized clause key — `E101` fires alongside
    // `E110`, and this fixer must not guess at a rewrite for text it
    // cannot parse.
    let src = "-> greet\n\n=== greet ===\n#@effects(bogus: mood)\nHi!\n-> END\n".to_owned();
    let session = session_with("test.ink", &src);
    let file = session.file_id("test.ink").expect("file id");
    let off = u32::try_from(src.find("#@effects").expect("cursor site")).expect("fits");
    let cx = FixCx::new(session.db());
    assert!(fixes_at(&cx, file, off).is_empty());
}

#[test]
fn e110_no_fix_for_a_dynamic_tag() {
    // Directives must be static; a `{…}` inline-logic child makes this
    // tag dynamic (`E046` also fires), and a text-based rewrite would
    // silently drop the interpolated part rather than translate it.
    let src = "VAR mood = 5\n-> greet\n\n=== greet ===\n#@effects(reads: {mood})\nHi!\n-> END\n"
        .to_owned();
    let session = session_with("test.ink", &src);
    let file = session.file_id("test.ink").expect("file id");
    let off = u32::try_from(src.find("#@effects").expect("cursor site")).expect("fits");
    let cx = FixCx::new(session.db());
    assert!(fixes_at(&cx, file, off).is_empty());
}

#[test]
fn e110_no_fix_for_a_bare_tag_with_no_arguments() {
    // Bare `#@effects` has no argument list — `E100` fires, and there
    // is nothing here to translate.
    let src = "-> greet\n\n=== greet ===\n#@effects\nHi!\n-> END\n".to_owned();
    let session = session_with("test.ink", &src);
    let file = session.file_id("test.ink").expect("file id");
    let off = u32::try_from(src.find("#@effects").expect("cursor site")).expect("fits");
    let cx = FixCx::new(session.db());
    assert!(fixes_at(&cx, file, off).is_empty());
}
