//! `hir::stamp_container_ids`: which ids stay put when the source changes.

#![allow(clippy::expect_used, clippy::panic)]
#![allow(clippy::disallowed_types, reason = "an empty map has no order")]

use brink_format::DefinitionId;
use brink_ir::{
    ContentPart, FileId, Stmt, SymbolIndex, SymbolInfo, SymbolKind, hir, stamp_container_ids,
};

/// Parse ink source, assemble the root-weave `HirFile` the way
/// `brink-db`'s `lower_file` does, and stamp it against an index that
/// resolves the one label these fixtures use (`opt`) to a name-hashed
/// id — the analyzer's real resolution behavior. The label-anchoring
/// tests assert exactly the stability that resolution provides; the
/// empty-index fallback is positional and would test the wrong thing.
/// (The full-pipeline analog runs in `brink-test-harness`, where a
/// real `symbol_index` is buildable — in-crate, the analyzer dev-dep
/// would link a second `brink-ir` and its types don't unify.)
fn stamped(src: &str) -> hir::HirFile {
    let parse = brink_syntax::parse(src);
    let tree = parse.tree();
    let (root_content, _top_knots, _d1) =
        brink_frontend_ink::lower_top_level(FileId(0), &tree, brink_ir::Layout::Brink);
    let (mut hir_file, _d2) = brink_frontend_ink::lower_declarations(FileId(0), &tree);
    hir_file.root_content = root_content;

    let mut index = SymbolIndex::default();
    let label_id = DefinitionId::from_path(brink_format::DefinitionTag::Address, "opt");
    index.by_name.insert("opt".to_owned(), vec![label_id]);
    index.symbols.insert(
        label_id,
        SymbolInfo {
            kind: SymbolKind::Label,
            file: FileId(0),
            range: rowan::TextRange::default(),
            id: label_id,
            name: "opt".to_owned(),
            params: Vec::new(),
            detail: None,
            scope: None,
            param_detail: None,
            module: None,
            visibility: brink_ir::symbols::Visibility::Public,
        },
    );

    let mut files = [(FileId(0), hir_file)];
    stamp_container_ids(&mut files, &index, &std::collections::HashMap::default());
    let [(_, out)] = files;
    out
}

fn as_choice_set(stmt: &Stmt) -> &hir::ChoiceSet {
    match stmt {
        Stmt::ChoiceSet(cs) => cs,
        other => panic!("expected ChoiceSet, got {other:?}"),
    }
}

/// First inline conditional's first-branch container id inside a block.
fn first_inline_cond_branch_id(block: &hir::Block) -> DefinitionId {
    for stmt in &block.stmts {
        if let Stmt::Content(c) = stmt {
            for part in &c.parts {
                if let ContentPart::InlineConditional(cond) = part {
                    return cond.branches[0]
                        .container_id
                        .expect("branch must be stamped");
                }
            }
        }
    }
    panic!("no inline conditional found in block");
}

/// The #1673/E060 pin: a block-level `{stopping:}` with a once-only
/// choice in TWO branches is legal ink. Recursing branch bodies under
/// the wrapper's scope with fresh per-branch counters stamped both
/// choices `{wrapper}.c-0` — one id on two containers. Branch bodies
/// now recurse under the branch's own indexed path.
#[test]
fn sequence_branch_choices_get_distinct_ids() {
    let hir_file = stamped("{stopping:\n- one\n  * choice A\n- two\n  * choice B\n}\n");
    let seq = hir_file
        .root_content
        .stmts
        .iter()
        .find_map(|s| match s {
            Stmt::Sequence(seq) => Some(seq),
            _ => None,
        })
        .expect("block sequence must lower");
    let ids: Vec<DefinitionId> = seq
        .branches
        .iter()
        .map(|b| {
            let cs = b
                .body
                .stmts
                .iter()
                .find_map(|s| match s {
                    Stmt::ChoiceSet(cs) => Some(cs),
                    _ => None,
                })
                .expect("branch must hold a choice set");
            cs.choices[0].container_id.expect("choice must be stamped")
        })
        .collect();
    assert!(
        ids.len() >= 2,
        "fixture must produce two branches, got {}",
        ids.len()
    );
    assert_ne!(
        ids[0], ids[1],
        "choices in two branches of one sequence must never share an id"
    );
}

/// Weave-block-local counters (ruled 2026-08-29): an edit inside one
/// choice's body must not shift anonymous conditional/sequence ids
/// inside a SIBLING choice's body. Under the old scope-global counter
/// the sibling's `b-{n}` moved on every earlier insertion.
#[test]
fn sibling_choice_body_ids_survive_edit_in_other_body() {
    let before = stamped("* first\n  {x: a | b}\n* second\n  {y: c | d}\n");
    let after = stamped("* first\n  {z: e | f}\n  {x: a | b}\n* second\n  {y: c | d}\n");

    let second_branch_id = |hf: &hir::HirFile| {
        let cs = as_choice_set(&hf.root_content.stmts[0]);
        first_inline_cond_branch_id(&cs.choices[1].body)
    };
    assert_eq!(
        second_branch_id(&before),
        second_branch_id(&after),
        "an insertion in `first`'s body must not renumber `second`'s body"
    );
}

/// Label anchoring (ruled 2026-08-29): a labeled choice's descendants
/// scope under `#lbl:{id}` — name-hashed, position-independent — so an
/// unlabeled sibling inserted BEFORE the labeled choice leaves the
/// whole subtree's ids untouched. The unlabeled contrast case pins
/// that the anonymous exposure (E157's subject) still exists without
/// a label.
#[test]
fn label_insulates_choice_subtree_from_earlier_siblings() {
    let before = stamped("* (opt) labeled\n  {p: q | r}\n");
    let after = stamped("* padding\n* (opt) labeled\n  {p: q | r}\n");

    let labeled = |hf: &hir::HirFile| {
        let cs = as_choice_set(&hf.root_content.stmts[0]);
        let choice = cs
            .choices
            .iter()
            .find(|c| c.label.is_some())
            .expect("labeled choice present");
        (
            choice.container_id.expect("stamped"),
            first_inline_cond_branch_id(&choice.body),
        )
    };
    assert_eq!(
        labeled(&before),
        labeled(&after),
        "a label must insulate the choice AND its subtree from sibling insertions"
    );

    // Contrast: without the label, the same insertion shifts the
    // choice's own positional id (c-0 → c-1) — the E157 exposure.
    let before_anon = stamped("* labeled\n  {p: q | r}\n");
    let after_anon = stamped("* padding\n* labeled\n  {p: q | r}\n");
    let anon_choice_id = |hf: &hir::HirFile, idx: usize| {
        as_choice_set(&hf.root_content.stmts[0]).choices[idx]
            .container_id
            .expect("stamped")
    };
    assert_ne!(
        anon_choice_id(&before_anon, 0),
        anon_choice_id(&after_anon, 1),
        "an unlabeled choice's id is positional and must shift — the E157 exposure"
    );
}
