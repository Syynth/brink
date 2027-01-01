//! `symbols::project_manifest`: the symbols a lowered file declares and uses.

#![expect(
    clippy::panic,
    reason = "test-only unwrap_or_else(|| panic!(...)) assertion helpers"
)]

use brink_ir::{FileId, HirFile, RefKind, SymbolKind, VisibilityMark, project_manifest};
use brink_syntax::parse;

fn lower(source: &str) -> HirFile {
    let parsed = parse(source);
    let tree = parsed.tree();
    let (hir, _legacy_manifest, diags) = brink_frontend_ink::lower(FileId(0), &tree);
    assert!(diags.is_empty(), "unexpected diagnostics: {diags:?}");
    hir
}

#[test]
fn docs_project_for_every_declaration_kind() {
    let hir = lower(
        "\
/// An external.
EXTERNAL ping(x)
/// A variable.
VAR health = 100
/// A constant.
CONST SPEED = 0.5
/// A list.
LIST mood = happy, sad
/// A knot.
== hub ==
intro
/// A nested stitch.
= market
stalls
/// A function knot.
== function damage(weapon) ==
~ return 1
",
    );
    let manifest = project_manifest(&hir);

    let doc_text = |kind: SymbolKind, name: &str| {
        manifest
            .docs
            .get(&(kind, name.to_string()))
            .unwrap_or_else(|| panic!("doc for {kind:?} {name}"))
            .doc
            .clone()
    };
    assert_eq!(
        doc_text(SymbolKind::External, "ping").as_deref(),
        Some("An external.")
    );
    assert_eq!(
        doc_text(SymbolKind::Variable, "health").as_deref(),
        Some("A variable.")
    );
    assert_eq!(
        doc_text(SymbolKind::Constant, "SPEED").as_deref(),
        Some("A constant.")
    );
    assert_eq!(
        doc_text(SymbolKind::List, "mood").as_deref(),
        Some("A list.")
    );
    assert_eq!(
        doc_text(SymbolKind::Knot, "hub").as_deref(),
        Some("A knot.")
    );
    assert_eq!(
        doc_text(SymbolKind::Stitch, "hub.market").as_deref(),
        Some("A nested stitch."),
        "nested stitch docs are keyed by qualified name"
    );
    assert_eq!(
        doc_text(SymbolKind::Knot, "damage").as_deref(),
        Some("A function knot.")
    );
}

#[test]
fn visibility_and_was_project_onto_declared_symbols() {
    let hir = lower(
        "\
== hub ==
#@was(old_hub)
#@private
Hello
-> END

#@was(old_health)
VAR health = 100
",
    );
    let manifest = project_manifest(&hir);

    assert_eq!(
        manifest.variables[0].was.as_ref().map(|(n, _)| n.as_str()),
        Some("old_health")
    );
    assert_eq!(manifest.knots[0].visibility, Some(VisibilityMark::Private));
    assert_eq!(
        manifest.knots[0].was.as_ref().map(|(n, _)| n.as_str()),
        Some("old_hub")
    );
}

#[test]
fn external_params_keep_their_names_not_just_a_count() {
    let hir = lower("EXTERNAL greet(name, times)\n");
    let manifest = project_manifest(&hir);

    let ext = &manifest.externals[0];
    assert_eq!(
        ext.params
            .iter()
            .map(|p| p.name.as_str())
            .collect::<Vec<_>>(),
        vec!["name", "times"]
    );
}

#[test]
fn list_items_project_with_qualified_names() {
    let hir = lower("LIST mood = happy, (sad), angry\n");
    let manifest = project_manifest(&hir);

    let names: Vec<_> = manifest
        .list_items
        .iter()
        .map(|s| s.name.as_str())
        .collect();
    assert_eq!(names, vec!["mood.happy", "mood.sad", "mood.angry"]);
}

#[test]
fn promoted_top_level_stitch_declares_bare_stitch_not_knot() {
    let hir = lower("= market\nstalls\n-> END\n");
    let manifest = project_manifest(&hir);

    assert!(manifest.knots.is_empty(), "no real knot in this file");
    assert_eq!(manifest.stitches.len(), 1);
    assert_eq!(manifest.stitches[0].name, "market");
}

#[test]
fn params_project_as_locals_scoped_to_their_container() {
    let hir = lower(
        "\
== hub(gold) ==
= market(item)
buy {item} for {gold}
-> END
",
    );
    let manifest = project_manifest(&hir);

    let hub_gold = manifest
        .locals
        .iter()
        .find(|l| l.name == "gold")
        .expect("knot param `gold` is a local");
    assert_eq!(hub_gold.kind, SymbolKind::Param);
    assert_eq!(hub_gold.scope.knot.as_deref(), Some("hub"));
    assert_eq!(hub_gold.scope.stitch, None);

    let market_item = manifest
        .locals
        .iter()
        .find(|l| l.name == "item")
        .expect("stitch param `item` is a local");
    assert_eq!(market_item.scope.knot.as_deref(), Some("hub"));
    assert_eq!(market_item.scope.stitch.as_deref(), Some("market"));
}

#[test]
fn temp_decl_and_for_loop_binding_project_as_temp_locals() {
    let hir = lower(
        "\
== hub ==
~ temp x = 1
~ { for y in #[1, 2, 3] { } }
-> END
",
    );
    let manifest = project_manifest(&hir);

    let temp_names: Vec<_> = manifest
        .locals
        .iter()
        .filter(|l| l.kind == SymbolKind::Temp)
        .map(|l| l.name.as_str())
        .collect();
    assert!(temp_names.contains(&"x"), "{temp_names:?}");
    assert!(temp_names.contains(&"y"), "{temp_names:?}");
}

#[test]
fn every_ref_kind_projects_with_the_right_scope_and_arg_count() {
    let hir = lower(
        "\
VAR g = 0
LIST L = a, b
STRUCT Point = #{ x: int }
EXTERNAL beep(n)

== hub ==
{g}
~ beep(1, 2)
~ temp chosen = (a, b)
~ temp p = Point#{ x: 1 }
-> away

=== away ===
-> END
",
    );
    let manifest = project_manifest(&hir);

    let find = |kind: RefKind, path: &str| {
        manifest
            .unresolved
            .iter()
            .find(|r| r.kind == kind && r.path == path)
            .unwrap_or_else(|| {
                panic!(
                    "expected a {kind:?} ref to `{path}`: {:?}",
                    manifest.unresolved
                )
            })
    };

    let variable = find(RefKind::Variable, "g");
    assert_eq!(variable.scope.knot.as_deref(), Some("hub"));
    assert_eq!(variable.arg_count, None);

    let func = find(RefKind::Function, "beep");
    assert_eq!(func.arg_count, Some(2));

    let list = find(RefKind::List, "a");
    assert_eq!(list.arg_count, None);

    let strukt = find(RefKind::Struct, "Point");
    assert_eq!(strukt.arg_count, None);

    // Issue #2156: a bare `-> away` (no call-args syntax) now records
    // `Some(0)`, not `None` — `arg_count` is always `Some(target.args.len())`
    // for a divert ref (0 for a bare divert), so `resolve_divert`'s arity
    // check (`E176`) can run uniformly rather than being permanently
    // gated off by a hardcoded `None`.
    let divert = find(RefKind::Divert, "away");
    assert_eq!(divert.arg_count, Some(0));
}

#[test]
fn choice_and_gather_labels_project_with_qualified_names() {
    let hir = lower(
        "\
== hub ==
* (opener) [Go] Onward.
- (settle) Settled.
-> END
",
    );
    let manifest = project_manifest(&hir);

    let names: Vec<_> = manifest.labels.iter().map(|s| s.name.as_str()).collect();
    assert!(names.contains(&"hub.opener"), "{names:?}");
    assert!(names.contains(&"hub.settle"), "{names:?}");
}
