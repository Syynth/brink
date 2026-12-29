//! Container ID stamping pass.
//!
//! Assigns `DefinitionId`s to every HIR node that will become a synthetic
//! LIR container (choice targets, gathers, conditional branches, sequence
//! wrappers). Runs after analysis, before LIR lowering.
//!
//! This replaces the LIR planning pass by pushing structural identity
//! upstream: the LIR lowerer reads pre-stamped IDs directly from HIR
//! nodes instead of re-walking the tree with synchronized counters.
//!
//! # Counter scoping and edit stability (ruled 2026-08-29)
//!
//! Anonymous ids hash from hierarchical scope paths whose numbered
//! segments come from three counters — choice (`c-N`), gather (`g-N`),
//! and the shared conditional/sequence counter (`b-N`/`s-N`). All three
//! are **weave-block-local**: fresh wherever the walk enters a body whose
//! scope path narrows to something unique to that body (a choice body, a
//! sequence branch, a label anchor), threaded through everything that
//! continues the enclosing weave (gather continuations, conditional
//! branch bodies, unlabeled blocks). The payoff is edit locality: an
//! insertion shifts anonymous ids only for later siblings *in the same
//! weave block*, never across the whole knot. (The `b-`/`s-` counter was
//! scope-global until the ruling — one counter per knot threaded through
//! all nesting — a relic of the two synchronized walks the pristine-HIR
//! stamping move retired; renumbering it was a one-time break for
//! anonymous save state.)
//!
//! A **label anchors its subtree**: a labeled choice's or labeled block's
//! descendants scope under `#lbl:{label_id}` rather than the positional
//! path, so naming a container makes everything inside it independent of
//! sibling edits — the strongest form of the E157 remediation.

use std::cell::RefCell;

use brink_format::{DefinitionId, DefinitionTag, IdHasher};

use crate::FileId;
use crate::determinism::LookupMap;
use crate::hir;
use crate::symbols::{SymbolIndex, SymbolInfo, SymbolKind};

/// The structural scope path every *anonymous* container in `file_path`'s
/// root-level weave hangs off (#1504).
///
/// A knot scopes its children under the knot name, so two files' *distinctly
/// named* knots can never mint the same anonymous path. Root content has no
/// such prefix at all: with an empty root scope path, file A's first root
/// choice and file B's first root choice both hash `c-0` and — because
/// address allocation is a pure hash with no collision avoidance — receive
/// the **same** `DefinitionId`. That id is the linker's address key
/// (last-write-wins) and the save key for visit counts, so the collision
/// miscompiles: picking a choice from the included file runs the entry file's
/// choice body.
///
/// ⚠ "Two files' knots can never mint the same anonymous path" stops being
/// true the moment two files legitimately declare a **same-named** knot
/// (M-2d, #790: `native_module_path` always differs per file, so
/// `insert_symbol` lets the pair coexist rather than raising a
/// duplicate-definition diagnostic) — `stamp_container_ids`'s per-knot loop
/// used to qualify by the bare knot name alone and collided on every
/// unlabeled descendant container exactly like this function's own root
/// content used to (issue #2229, the 4th M-2d collision site; #2197/#2213/
/// #2215/#2226 are the other three). That loop now qualifies its own scope
/// path through this same function — the fix this doc's own false
/// invariant should have named from the start.
///
/// Qualifying by the *file* rather than by the owning module is deliberate.
/// An `INCLUDE`d file with no `#@module` of its own inherits its includer's
/// module (`docs/modules-spec.md` §1), so a module qualifier leaves exactly
/// the shape #1504 was filed against still colliding; two distinct files
/// always have distinct paths. See `docs/root-content-identity-findings.md`.
///
/// The `#` prefix is what makes the qualifier collision-proof against
/// authored scope paths: `#` is not legal in a knot, stitch or label name,
/// and the synthesized segments are all `c-N`/`g-N`/`b-N`/`s-N` — `-` not
/// being legal in an authored identifier either. (Choice segments only
/// actually spell `c-N` since #2229's review pass: `stamp_stmt` used to
/// write bare `c{n}`, contra this very sentence, which an authored knot
/// legally named `c0` could equal — colliding with a root anonymous
/// choice's subtree the moment knot interiors joined this shared `#file:`
/// namespace.)
///
/// `None` (a file whose path the caller did not supply — only in-crate test
/// harnesses do that) yields an empty qualifier, i.e. the pre-#1504 paths.
#[must_use]
pub fn root_content_scope_path(file_path: Option<&str>) -> String {
    match file_path {
        Some(path) if !path.is_empty() => format!("#file:{path}"),
        _ => String::new(),
    }
}

/// Stamp container IDs on all HIR files.
///
/// Must be called after analysis (needs `SymbolIndex` for labeled containers)
/// and before LIR lowering.
///
/// `file_paths` supplies each file's registered project path, which
/// qualifies both the root-content scope path (see
/// [`root_content_scope_path`]) and, since issue #2229, every knot's own
/// interior scope path the same way (root-scope-prefixed via [`qualify`]).
/// Name-based lookups (`label_scope`) stay unqualified throughout: an
/// author's label — root-level or knot-scoped — is addressed by its bare
/// (optionally knot/stitch-qualified) name from anywhere in the project,
/// and the analyzer's `SymbolIndex` keys it that way.
#[expect(
    clippy::implicit_hasher,
    reason = "internal API, no need to generalize"
)]
pub fn stamp_container_ids(
    files: &mut [(FileId, hir::HirFile)],
    index: &SymbolIndex,
    file_paths: &LookupMap<FileId, String>,
) {
    let cx = &StampCx {
        index,
        embedded: RefCell::default(),
    };
    for (file_id, hir_file) in files {
        // Root content — scoped by the owning file (#1504), counters start
        // at 0. The *label* scope stays empty: root labels are addressed by
        // bare name.
        let mut seq = 0;
        let root_scope = root_content_scope_path(file_paths.get(file_id).map(String::as_str));
        stamp_block(
            &mut hir_file.root_content,
            *file_id,
            &root_scope,
            "",
            cx,
            &mut seq,
        );

        // File-scope `VAR`/`CONST` initializers (issue #1727) — these are
        // flat, non-recursive `HirFile` vecs, not part of `root_content`'s
        // block tree, so `stamp_block` above never reaches them. A default
        // that is itself a lambda literal (issue #1774,
        // `lir::lower::decls::eval_const_lambda`) is lowered with an
        // **empty** `ctx.scope_path` qualified by the same file's
        // `root_scope` prefix (`GlobalLambdaCtx`'s `set_path_prefix` call in
        // `collect_globals`) — exactly `root_scope` itself, the same
        // qualifier root content's own anonymous containers use.
        for cst in &mut hir_file.constants {
            stamp_lambdas_in_expr(&mut cst.value, *file_id, &root_scope, "", cx);
        }
        for var in &mut hir_file.variables {
            stamp_lambdas_in_expr(&mut var.value, *file_id, &root_scope, "", cx);
        }

        for knot in &mut hir_file.knots {
            // `knot_path` (the *label* scope) stays bare — it must match
            // the unqualified `{knot}.{label}` naming
            // `insert_symbol`/`lookup_label_id` key `SymbolIndex.by_name`
            // by (`manifest.rs`'s `format!("{k}.{s}.", …)`), addressed by
            // bare name from anywhere in the project. `knot_scope` (the
            // *anonymous-container hashing* scope) gets the same per-file
            // `#file:{path}` qualifier root content already carries
            // ([`root_content_scope_path`], #1504) — this is the 4th M-2d
            // collision site (#2229): two files legitimately declaring a
            // same-named knot (their `native_module_path`s always differ,
            // so `insert_symbol` lets them coexist, #790) previously
            // stamped every *unlabeled* descendant container at the same
            // structural position (`start.0.c-0`) to the identical
            // `DefinitionId`, tripping the #1673 duplicate-id `E060`
            // codegen guard the moment both files' container trees were
            // walked. `root_scope` is already file-qualified and empty for
            // a caller that supplied no file path (in-crate test
            // harnesses), so `qualify` degrades to the pre-#2229 bare
            // `knot_path` in that case — byte-identical single-file/no-path
            // behavior.
            let knot_path = &knot.name.text;
            let knot_scope = qualify(&root_scope, knot_path);
            let mut seq = 0;
            stamp_block(
                &mut knot.body,
                *file_id,
                &knot_scope,
                knot_path,
                cx,
                &mut seq,
            );

            for stitch in &mut knot.stitches {
                let stitch_path = format!("{knot_path}.{}", stitch.name.text);
                let stitch_scope = qualify(&root_scope, &stitch_path);
                let mut seq = 0;
                stamp_block(
                    &mut stitch.body,
                    *file_id,
                    &stitch_scope,
                    &stitch_path,
                    cx,
                    &mut seq,
                );
            }
        }
    }
}

/// What the walk needs everywhere.
struct StampCx<'a> {
    index: &'a SymbolIndex,
    /// How many embedded constructs each scope has had so far.
    embedded: RefCell<LookupMap<String, usize>>,
}

impl StampCx<'_> {
    /// A path of its own for the next construct that `scope_path` holds
    /// somewhere other than on a plain line: a `{…}` in a choice's text, a
    /// tag, a string or a markup span. Those aren't numbered with the lines
    /// (`s-{n}`, `b-{n}`), so they get numbers of their own.
    fn embedded_scope(&self, scope_path: &str) -> String {
        let mut embedded = self.embedded.borrow_mut();
        let next = embedded.entry(scope_path.to_owned()).or_default();
        let path = qualify(scope_path, &format!("t-{next}"));
        *next += 1;
        path
    }
}

/// Stamp container IDs on all structural statements in a block.
fn stamp_block(
    block: &mut hir::Block,
    file: FileId,
    scope_path: &str,
    label_scope: &str,
    cx: &StampCx<'_>,
    seq_counter: &mut usize,
) {
    let mut choice_counter = 0usize;
    let mut gather_counter = 0usize;

    stamp_stmts(
        &mut block.stmts,
        file,
        scope_path,
        label_scope,
        cx,
        seq_counter,
        &mut choice_counter,
        &mut gather_counter,
    );
}

/// [`stamp_stmt`] on every statement of one body.
#[expect(
    clippy::too_many_arguments,
    reason = "the same context and counters `stamp_stmt` takes"
)]
fn stamp_stmts(
    stmts: &mut [hir::Stmt],
    file: FileId,
    scope_path: &str,
    label_scope: &str,
    cx: &StampCx<'_>,
    seq_counter: &mut usize,
    choice_counter: &mut usize,
    gather_counter: &mut usize,
) {
    for stmt in stmts.iter_mut() {
        stamp_stmt(
            stmt,
            file,
            scope_path,
            label_scope,
            cx,
            seq_counter,
            choice_counter,
            gather_counter,
        );
    }
    // Open choices go on at the next gather, which has its id only now.
    for i in 0..stmts.len() {
        let next_gather = stmts[i + 1..].iter().find_map(hir::Stmt::gather_id);
        if let hir::Stmt::ChoiceSet(cs) = &mut stmts[i]
            && let Some(open) = &mut cs.open
        {
            open.loose_end = next_gather;
        }
    }
}

/// Stamp container IDs on a single statement and recurse into children.
///
/// `file`: the file whose declarations this statement belongs to — see
/// [`lookup_label_id`]'s doc. Threaded down from [`stamp_block`] for the
/// primary weave walk and from every lambda-stamping call site (issue
/// #2215) so a labeled gather/choice/block reached through a
/// content-embedded inline conditional/sequence
/// (`stamp_lambdas_in_content_part`'s `InlineConditional`/
/// `InlineSequence` arms, or transitively via `stamp_lambdas_in_expr`'s
/// `Fragment` arm when a block-capture's own captured content line
/// carries one of these mid-line) gets the same same-file-preferred label
/// lookup the primary walk already gets — every call site has a real
/// `FileId` in scope, so there is no longer an unscoped case to fall back
/// to.
#[expect(
    clippy::too_many_lines,
    reason = "structural match over all statement types"
)]
#[expect(
    clippy::too_many_arguments,
    reason = "issue #2197 added `file` for label self-identity; a context struct isn't worth it \
              for one more threaded parameter"
)]
fn stamp_stmt(
    stmt: &mut hir::Stmt,
    file: FileId,
    scope_path: &str,
    label_scope: &str,
    cx: &StampCx<'_>,
    seq_counter: &mut usize,
    choice_counter: &mut usize,
    gather_counter: &mut usize,
) {
    match stmt {
        hir::Stmt::ChoiceSet(cs) => {
            // Gather container ID — from label lookup or scope path.
            let gather_id = if let Some(ref label) = cs.continuation.label {
                let label_path = qualify(label_scope, &label.text);
                lookup_label_id(cx.index, file, &label_path)
                    .unwrap_or_else(|| alloc_address(&format!("{scope_path}.g-{gather_counter}")))
            } else {
                alloc_address(&format!("{scope_path}.g-{gather_counter}"))
            };
            cs.gather_id = Some(gather_id);
            cs.continuation.container_id = Some(gather_id);
            *gather_counter += 1;

            // Choice target container IDs. The synthesized segment is
            // `c-{n}` — dash-separated like `g-N`/`b-N`/`s-N`, exactly as
            // [`root_content_scope_path`]'s doc always claimed — NOT the
            // bare `c{n}` this used to spell. The dash is load-bearing
            // (issue #2229 review): `c0` is a perfectly legal authored
            // knot name, and once knot interiors share the root `#file:`
            // namespace, an authored knot `c0` hashes the same scope as a
            // root-level anonymous choice's subtree (`{root}.c0`),
            // colliding every same-position descendant (`E060`). `-` is
            // not legal in any authored identifier, so a dashed segment
            // can never equal one.
            for choice in &mut cs.choices {
                let choice_id = if let Some(ref label) = choice.label {
                    let label_path = qualify(label_scope, &label.text);
                    lookup_label_id(cx.index, file, &label_path).unwrap_or_else(|| {
                        alloc_address(&format!("{scope_path}.c-{choice_counter}"))
                    })
                } else {
                    alloc_address(&format!("{scope_path}.c-{choice_counter}"))
                };
                choice.container_id = Some(choice_id);
                *choice_counter += 1;

                // A lambda in the choice's own condition/content (issue
                // #1727) is lowered *before* `ctx.scope_path` narrows to the
                // choice's own scope (`lir::lower::mod.rs`'s
                // `lower_choice`: the block scope opens, then
                // condition/content lower, and only the *body* lowering
                // below gets the narrowed `.c-{n}` scope) — so these stamp
                // at the parent `scope_path`, not `child_scope`.
                if let Some(cond) = &mut choice.condition {
                    stamp_lambdas_in_expr(cond, file, scope_path, label_scope, cx);
                }
                for c in [
                    &mut choice.start_content,
                    &mut choice.bracket_content,
                    &mut choice.inner_content,
                ]
                .into_iter()
                .flatten()
                {
                    stamp_lambdas_in_content(c, file, scope_path, label_scope, cx);
                }
                for tag in &mut choice.tags {
                    for part in &mut tag.parts {
                        stamp_lambdas_in_content_part(part, file, scope_path, label_scope, cx);
                    }
                }

                // Recurse into choice body with narrowed scope. A *labeled*
                // choice anchors its descendants on the label's own id
                // (ruled 2026-08-29, #3234 follow-up): the label id is
                // name-hashed — stable under any sibling edit — so hanging
                // the subtree off `#lbl:{id}` instead of the positional
                // `.c-{n}` makes the label insulate everything inside it,
                // not just the choice's own visit state. `#`/`$` are both
                // illegal in authored identifiers, so the anchor can never
                // equal an authored scope segment (same argument as
                // [`root_content_scope_path`]'s `#file:` qualifier), and
                // uniqueness is inherited from the label id itself.
                let child_scope = if choice.label.is_some() {
                    format!("#lbl:{choice_id}")
                } else {
                    format!("{scope_path}.c-{}", *choice_counter - 1)
                };
                let mut child_choice_counter = 0;
                let mut child_gather_counter = 0;
                let mut child_seq_counter = 0;
                stamp_stmts(
                    &mut choice.body.stmts,
                    file,
                    &child_scope,
                    label_scope,
                    cx,
                    &mut child_seq_counter,
                    &mut child_choice_counter,
                    &mut child_gather_counter,
                );
            }

            // Recurse into continuation — shares parent scope and counters.
            stamp_stmts(
                &mut cs.continuation.stmts,
                file,
                scope_path,
                label_scope,
                cx,
                seq_counter,
                choice_counter,
                gather_counter,
            );
        }

        hir::Stmt::LabeledBlock(block) => {
            if block.label.is_some() {
                let label_path = block
                    .label
                    .as_ref()
                    .map_or_default(|l| qualify(label_scope, &l.text));
                let label_id = lookup_label_id(cx.index, file, &label_path)
                    .unwrap_or_else(|| alloc_address(&label_path));
                block.container_id = Some(label_id);

                // Register as gather target for the lowerer.
                *gather_counter += 1;

                // Anchor descendants on the label id (same rule as a
                // labeled choice's body above): the subtree's anonymous
                // ids become independent of the block's own position.
                let child_scope = format!("#lbl:{label_id}");
                let mut child_seq = 0;
                let mut child_choice = 0;
                let mut child_gather = 0;
                stamp_stmts(
                    &mut block.stmts,
                    file,
                    &child_scope,
                    label_scope,
                    cx,
                    &mut child_seq,
                    &mut child_choice,
                    &mut child_gather,
                );
            } else {
                // The gather after open choices or an `INCLUDE`. A path of its own,
                // so that it doesn't renumber the gathers around it.
                let path = cx.embedded_scope(&format!("{scope_path}.i"));
                block.container_id = Some(alloc_address(&path));
                stamp_stmts(
                    &mut block.stmts,
                    file,
                    scope_path,
                    label_scope,
                    cx,
                    seq_counter,
                    choice_counter,
                    gather_counter,
                );
            }
        }

        hir::Stmt::Conditional(cond) => {
            let cond_idx = *seq_counter;
            *seq_counter += 1;
            let cond_scope = format!("b-{cond_idx}");

            // The switch expression (`{expr: - val: …}`) and each branch's
            // own condition lower *before* `ctx.scope_path` narrows to that
            // branch (`lir::lower::mod.rs`'s `Stmt::Conditional` arm: the
            // condition/`as`-binding lowers, then `ctx.scope_path =
            // branch_scope` is set) — issue #1727 stamps a lambda there at
            // the parent `scope_path`, matching that order.
            if let hir::CondKind::Switch(e) = &mut cond.kind {
                stamp_lambdas_in_expr(e, file, scope_path, label_scope, cx);
            }

            for (branch_idx, branch) in cond.branches.iter_mut().enumerate() {
                let branch_scope = if scope_path.is_empty() {
                    format!("{cond_scope}.{branch_idx}")
                } else {
                    format!("{scope_path}.{cond_scope}.{branch_idx}")
                };
                let branch_id = alloc_address(&branch_scope);
                branch.container_id = Some(branch_id);

                if let Some(bc) = &mut branch.condition {
                    stamp_lambdas_in_expr(bc, file, scope_path, label_scope, cx);
                }

                // Recurse into branch body — shares parent choice/gather counters.
                stamp_stmts(
                    &mut branch.body.stmts,
                    file,
                    &branch_scope,
                    label_scope,
                    cx,
                    seq_counter,
                    choice_counter,
                    gather_counter,
                );
            }
        }

        hir::Stmt::Sequence(seq) => {
            let seq_idx = *seq_counter;
            *seq_counter += 1;
            let display_name = format!("s-{seq_idx}");
            let child_scope = if scope_path.is_empty() {
                display_name.clone()
            } else {
                format!("{scope_path}.{display_name}")
            };
            let wrapper_id = alloc_address(&child_scope);
            seq.container_id = Some(wrapper_id);

            // Each branch gets its own container ID.
            for (branch_idx, branch) in seq.branches.iter_mut().enumerate() {
                let branch_path = if child_scope.is_empty() {
                    format!("{branch_idx}")
                } else {
                    format!("{child_scope}.{branch_idx}")
                };
                let branch_id = alloc_address(&branch_path);
                branch.body.container_id = Some(branch_id);

                // Sequence branches get fresh counters, and recurse under
                // the BRANCH's own path, not the wrapper's. Recursing under
                // the wrapper (`child_scope`) with fresh per-branch
                // counters stamped a choice in branch 0 and a choice in
                // branch 1 both as `{wrapper}.c-0` — one `DefinitionId` on
                // two containers, tripping the #1673 E060 guard on legal
                // ink (a block-level `{stopping:}` with a choice in two
                // branches). The branch index in the path is what keeps
                // fresh counters collision-free.
                let mut bseq = 0;
                let mut bc = 0;
                let mut gc = 0;
                stamp_stmts(
                    &mut branch.body.stmts,
                    file,
                    &branch_path,
                    label_scope,
                    cx,
                    &mut bseq,
                    &mut bc,
                    &mut gc,
                );
            }
        }

        // None of these statement types ever produce a *structural*
        // container (choice/gather/branch/sequence-wrapper) — but every one
        // of them can carry an embedded `Expr::Lambda` (issue #1727), so
        // each still needs a scan at the current `scope_path`. T1b `~ { … }`
        // blocks (docs/t1b-surface-spec.md §2): `BlockStmt` is a closed set
        // with no variant for any *weave* concept, so nothing inside a
        // logic block can ever need a synthetic LIR container — the seam
        // rule enforces that by construction, not by a check here — but a
        // logic block's statements are exactly where a `let f = |x| …;`
        // most commonly lives, so `LogicBlock` gets the fullest walk below.
        hir::Stmt::Content(content) => {
            // #3275 (stage 3a): EVERY top-level inline construct on a weave
            // content line stamps here, on the PRISTINE tree — with exactly
            // the scope paths and counter values the post-normalize walk
            // used to derive for the lifted `Stmt::Sequence`/
            // `Stmt::Conditional` (the lift preserves statement position,
            // so a single-construct line's ids are byte-identical to the
            // pre-3a scheme). `normalize_file`'s lift now INHERITS these
            // ids instead of a later walk re-minting them, so an id exists
            // before any clone does and a cloned stateful alternative can
            // share its container (ruled 2026-08-29 on #3275). A
            // variant-claimed line stamps identically — its branches are
            // textual, so the branch recursion is a no-op — which is why
            // this arm no longer consults `claims_variant_line` at all.
            for part in &mut content.parts {
                stamp_inline_part(
                    part,
                    file,
                    scope_path,
                    label_scope,
                    cx,
                    seq_counter,
                    choice_counter,
                    gather_counter,
                );
            }
            // Lambda scan for the non-structural parts (interpolations,
            // spans) and tags. The inline constructs were fully covered
            // above — branch bodies via `stamp_stmt`, conditions inside
            // `stamp_inline_part` — and running the content-embedded scan
            // over them too would re-stamp their branch bodies under the
            // fresh-counter convention, clobbering the structural ids just
            // minted.
            for part in &mut content.parts {
                if !matches!(
                    part,
                    hir::ContentPart::InlineSequence(_) | hir::ContentPart::InlineConditional(_)
                ) {
                    stamp_lambdas_in_content_part(part, file, scope_path, label_scope, cx);
                }
            }
            for tag in &mut content.tags {
                for part in &mut tag.parts {
                    stamp_lambdas_in_content_part(part, file, scope_path, label_scope, cx);
                }
            }
        }
        hir::Stmt::Divert(d) => {
            for a in &mut d.target.args {
                stamp_lambdas_in_expr(a, file, scope_path, label_scope, cx);
            }
        }
        hir::Stmt::TunnelCall(t) => {
            for target in &mut t.targets {
                for a in &mut target.args {
                    stamp_lambdas_in_expr(a, file, scope_path, label_scope, cx);
                }
            }
        }
        hir::Stmt::ThreadStart(t) => {
            for a in &mut t.target.args {
                stamp_lambdas_in_expr(a, file, scope_path, label_scope, cx);
            }
        }
        hir::Stmt::TempDecl(t) => {
            if let Some(e) = &mut t.value {
                stamp_lambdas_in_expr(e, file, scope_path, label_scope, cx);
            }
        }
        hir::Stmt::Assignment(a) => {
            stamp_lambdas_in_expr(&mut a.target, file, scope_path, label_scope, cx);
            stamp_lambdas_in_expr(&mut a.value, file, scope_path, label_scope, cx);
        }
        hir::Stmt::Return(r) => {
            if let Some(e) = &mut r.value {
                stamp_lambdas_in_expr(e, file, scope_path, label_scope, cx);
            }
            for a in &mut r.onwards_args {
                stamp_lambdas_in_expr(a, file, scope_path, label_scope, cx);
            }
        }
        // Issue #2108: the attach handler's call expression could embed a
        // lambda the same way any other call argument can — scan it like
        // `ExprStmt` does. `EndElementRun` carries no expression, like
        // `EndOfLine`.
        hir::Stmt::ExprStmt(e) | hir::Stmt::AttachElement(e) => {
            stamp_lambdas_in_expr(e, file, scope_path, label_scope, cx);
        }
        hir::Stmt::EndOfLine | hir::Stmt::EndElementRun | hir::Stmt::Include(_) => {}
        hir::Stmt::LogicBlock(lb) => {
            stamp_lambdas_in_block_stmts(&mut lb.stmts, file, scope_path, label_scope, cx);
        }
        // `await` (docs/flow-suspension-spec.md §3): the resume-container
        // synthesis (§3, a synthetic container id + tunnel-return stack) is
        // FS-2's later step, gated behind the FS-3 runtime; the construct is
        // fenced at LIR lowering (E052) here and stamps no container yet —
        // but its condition expression is still ordinary HIR that could
        // embed a lambda, so it still gets scanned.
        hir::Stmt::Await(a) => {
            if let Some(c) = &mut a.condition {
                stamp_lambdas_in_expr(c, file, scope_path, label_scope, cx);
            }
        }
    }
}

/// Stamp a weave content line's top-level inline construct (#3275, stage
/// 3a) with the scope paths and counter consumption the post-normalize
/// walk used to apply to its LIFTED form — `try_lift_inline` inherits
/// these ids, never re-mints. Non-construct parts pass through untouched
/// (the caller's lambda scan covers them). Only TOP-LEVEL parts stamp
/// structurally: a construct nested inside a `Span` stays on the
/// content-embedded convention (`stamp_lambdas_in_content_part`), matching
/// LIR's inline lowering, which never lifts span children.
#[expect(
    clippy::too_many_arguments,
    reason = "same threaded walk state as `stamp_stmt`, same #2197 tradeoff"
)]
fn stamp_inline_part(
    part: &mut hir::ContentPart,
    file: FileId,
    scope_path: &str,
    label_scope: &str,
    cx: &StampCx<'_>,
    seq_counter: &mut usize,
    choice_counter: &mut usize,
    gather_counter: &mut usize,
) {
    match part {
        hir::ContentPart::InlineSequence(seq) => {
            // Mirrors the `Stmt::Sequence` arm: wrapper `s-{n}`, branch
            // `.{idx}`, branch bodies at the BRANCH's own path with all
            // three counters fresh (see that arm's comment for why the
            // branch index in the path is what keeps fresh counters
            // collision-free).
            let seq_idx = *seq_counter;
            *seq_counter += 1;
            let display_name = format!("s-{seq_idx}");
            let child_scope = if scope_path.is_empty() {
                display_name
            } else {
                format!("{scope_path}.{display_name}")
            };
            seq.container_id = Some(alloc_address(&child_scope));
            for (branch_idx, branch) in seq.branches.iter_mut().enumerate() {
                let branch_path = format!("{child_scope}.{branch_idx}");
                branch.body.container_id = Some(alloc_address(&branch_path));
                let mut bseq = 0;
                let mut bc = 0;
                let mut gc = 0;
                stamp_stmts(
                    &mut branch.body.stmts,
                    file,
                    &branch_path,
                    label_scope,
                    cx,
                    &mut bseq,
                    &mut bc,
                    &mut gc,
                );
            }
        }
        hir::ContentPart::InlineConditional(cond) => {
            // Mirrors the `Stmt::Conditional` arm: branch scope
            // `{scope}.b-{n}.{idx}`, all three counters shared with the
            // enclosing scope.
            let cond_idx = *seq_counter;
            *seq_counter += 1;
            let cond_scope = format!("b-{cond_idx}");
            if let hir::CondKind::Switch(e) = &mut cond.kind {
                stamp_lambdas_in_expr(e, file, scope_path, label_scope, cx);
            }
            for (branch_idx, branch) in cond.branches.iter_mut().enumerate() {
                let branch_scope = if scope_path.is_empty() {
                    format!("{cond_scope}.{branch_idx}")
                } else {
                    format!("{scope_path}.{cond_scope}.{branch_idx}")
                };
                branch.container_id = Some(alloc_address(&branch_scope));
                if let Some(bc) = &mut branch.condition {
                    stamp_lambdas_in_expr(bc, file, scope_path, label_scope, cx);
                }
                stamp_stmts(
                    &mut branch.body.stmts,
                    file,
                    &branch_scope,
                    label_scope,
                    cx,
                    seq_counter,
                    choice_counter,
                    gather_counter,
                );
            }
        }
        _ => {}
    }
}

// ─── Clone id derivation (#3275, stage 3a) ─────────────────────────────
//
// `normalize_file`'s lift splices prefix/suffix content into every branch
// of the lifted construct — CLONING any other inline construct (and any
// lambda) that shared the line. Ids are stamped before the lift now, so a
// clone arrives carrying its original's id; two containers must never
// share one (#1673). The rules, per the 2026-08-29 #3275 ruling:
//
// * a cloned STATEFUL alternative (`ContentPart::InlineSequence`) shares
//   the original's visit-count STATE — ink's "advances each time the line
//   is viewed" — without sharing its body: the clone's wrapper and branch
//   ids re-derive like everything else, and `Sequence::counter_id` records
//   the original, which codegen reads and advances (`TouchVisit`) to pick
//   the clone's branch (#3401). Clone 0 keeps the original id, so exactly
//   one container carries the counted state — a bodied wrapper when that
//   site lifts, or the variant path's empty stub when it claims.
// * everything else (a cloned stateless conditional's branches, cloned
//   lambdas, anonymous containers inside cloned branch bodies) re-derives
//   per clone from the original id + a salt that mixes the LIFTING
//   construct's own identity with the host branch index
//   (`normalize.rs`'s `lift_salt`) — clone bodies differ (different
//   spliced text), so they must be distinct containers, and the salt must
//   not compose commutatively across lift levels (issue #3386).
// * clone 0 keeps original ids (`salt == 0` is the identity), so the
//   stamped id stays live on exactly one container and derivation only
//   touches genuine duplicates.

/// Derive a deterministic child id from a stamped one: the [`IdHasher`]
/// hash of the base id, `kind` and `salt`, tagged as an address like the
/// ids [`alloc_address`] mints.
#[must_use]
pub(crate) fn derive_id(base: DefinitionId, kind: &str, salt: u64) -> DefinitionId {
    let hash = IdHasher::new()
        .write_id(base)
        .write_str(kind)
        .write_u64(salt)
        .finish();
    DefinitionId::new(DefinitionTag::Address, hash)
}

/// Re-derive every container/lambda id in a cloned run of content parts
/// (see the module section comment above). `salt == 0` is a no-op. A
/// cloned stateful alternative gets its own wrapper id like everything
/// else, but remembers the original as its `counter_id` (#3401): its branch
/// index is computed from the ORIGINAL container's visit count, so every
/// clone advances one shared state while keeping a distinct body.
pub(crate) fn rederive_cloned_parts(parts: &mut [hir::ContentPart], salt: u64) {
    if salt != 0 {
        rederive_parts_inner(
            parts,
            CloneIds {
                salt,
                own_state: false,
            },
        );
    }
}

/// Derive new container ids for a whole copy of a file's root content, the
/// second time it's `INCLUDE`d. `copy` 0 is the original.
pub(crate) fn rederive_cloned_block(block: &mut hir::Block, copy: u64) {
    if copy != 0 {
        let clone = CloneIds {
            salt: copy,
            own_state: true,
        };
        rederive_block_inner(block, clone);
    }
}

/// How the ids of one clone follow from the original's.
#[derive(Clone, Copy)]
struct CloneIds {
    salt: u64,
    /// Whether stateful alternatives count on their own, apart from the
    /// original's (#3401).
    own_state: bool,
}

impl CloneIds {
    fn id(self, original: DefinitionId) -> DefinitionId {
        derive_id(original, "clone", self.salt)
    }
}

/// The #3401 clone rule for a stateful alternative: a derived wrapper id
/// (this clone's body is its own container), branch ids derived like any
/// cloned block, and `counter_id` pinned to the ORIGINAL — a clone of a
/// clone keeps the first original, never a derived intermediate.
fn rederive_cloned_sequence(seq: &mut hir::Sequence, clone: CloneIds) {
    if let Some(id) = seq.container_id {
        if !clone.own_state {
            seq.counter_id.get_or_insert(id);
        } else if let Some(counter) = &mut seq.counter_id {
            *counter = clone.id(*counter);
        }
        seq.container_id = Some(clone.id(id));
    }
    for branch in &mut seq.branches {
        if let Some(id) = branch.body.container_id {
            branch.body.container_id = Some(clone.id(id));
        }
        rederive_block_inner(&mut branch.body, clone);
    }
}

fn rederive_parts_inner(parts: &mut [hir::ContentPart], clone: CloneIds) {
    for part in parts {
        match part {
            hir::ContentPart::InlineSequence(seq) => rederive_cloned_sequence(seq, clone),
            hir::ContentPart::InlineConditional(cond) => {
                if let hir::CondKind::Switch(e) = &mut cond.kind {
                    rederive_cloned_expr(e, clone);
                }
                for branch in &mut cond.branches {
                    if let Some(id) = branch.container_id {
                        branch.container_id = Some(clone.id(id));
                    }
                    if let Some(c) = &mut branch.condition {
                        rederive_cloned_expr(c, clone);
                    }
                    rederive_block_inner(&mut branch.body, clone);
                }
            }
            hir::ContentPart::Interpolation(e) => rederive_cloned_expr(e, clone),
            hir::ContentPart::Span(span) => {
                rederive_parts_inner(&mut span.children, clone);
            }
            hir::ContentPart::Text(_) | hir::ContentPart::Glue | hir::ContentPart::Spring => {}
        }
    }
}

fn rederive_content(content: &mut hir::Content, clone: CloneIds) {
    rederive_parts_inner(&mut content.parts, clone);
    for tag in &mut content.tags {
        rederive_parts_inner(&mut tag.parts, clone);
    }
}

fn rederive_block_inner(block: &mut hir::Block, clone: CloneIds) {
    if let Some(id) = block.container_id {
        block.container_id = Some(clone.id(id));
    }
    for stmt in &mut block.stmts {
        rederive_stmt_inner(stmt, clone);
    }
}

fn rederive_stmt_inner(stmt: &mut hir::Stmt, clone: CloneIds) {
    match stmt {
        hir::Stmt::ChoiceSet(cs) => rederive_choice_set(cs, clone),
        hir::Stmt::LabeledBlock(block) => {
            // The lift never clones one with a label (`lift_index` lifts it
            // first); a file that's `INCLUDE`d twice does. The label leads to
            // the first copy.
            rederive_block_inner(block, clone);
        }
        hir::Stmt::Conditional(cond) => {
            for branch in &mut cond.branches {
                if let Some(id) = branch.container_id {
                    branch.container_id = Some(clone.id(id));
                }
                rederive_block_inner(&mut branch.body, clone);
            }
        }
        hir::Stmt::Sequence(seq) => rederive_cloned_sequence(seq, clone),
        hir::Stmt::Content(content) => rederive_content(content, clone),
        hir::Stmt::Divert(d) => {
            for a in &mut d.target.args {
                rederive_cloned_expr(a, clone);
            }
        }
        hir::Stmt::TunnelCall(t) => {
            for target in &mut t.targets {
                for a in &mut target.args {
                    rederive_cloned_expr(a, clone);
                }
            }
        }
        hir::Stmt::ThreadStart(t) => {
            for a in &mut t.target.args {
                rederive_cloned_expr(a, clone);
            }
        }
        hir::Stmt::TempDecl(t) => {
            if let Some(e) = &mut t.value {
                rederive_cloned_expr(e, clone);
            }
        }
        hir::Stmt::Assignment(a) => {
            rederive_cloned_expr(&mut a.target, clone);
            rederive_cloned_expr(&mut a.value, clone);
        }
        hir::Stmt::Return(r) => {
            if let Some(e) = &mut r.value {
                rederive_cloned_expr(e, clone);
            }
            for a in &mut r.onwards_args {
                rederive_cloned_expr(a, clone);
            }
        }
        hir::Stmt::ExprStmt(e) | hir::Stmt::AttachElement(e) => {
            rederive_cloned_expr(e, clone);
        }
        hir::Stmt::LogicBlock(lb) => {
            for s in &mut lb.stmts {
                rederive_cloned_block_stmt(s, clone);
            }
        }
        hir::Stmt::Await(a) => {
            if let Some(c) = &mut a.condition {
                rederive_cloned_expr(c, clone);
            }
        }
        hir::Stmt::EndOfLine | hir::Stmt::EndElementRun | hir::Stmt::Include(_) => {}
    }
}

/// The `BlockStmt` half of the cloned-lambda walk: `BlockStmt` mints no
/// container ids of its own, but its expressions can hold nested lambdas.
fn rederive_cloned_block_stmt(stmt: &mut hir::BlockStmt, clone: CloneIds) {
    match stmt {
        hir::BlockStmt::TempDecl(t) => {
            if let Some(e) = &mut t.value {
                rederive_cloned_expr(e, clone);
            }
        }
        hir::BlockStmt::Assignment(a) => {
            rederive_cloned_expr(&mut a.target, clone);
            rederive_cloned_expr(&mut a.value, clone);
        }
        hir::BlockStmt::Return(r) => {
            if let Some(e) = &mut r.value {
                rederive_cloned_expr(e, clone);
            }
            for a in &mut r.onwards_args {
                rederive_cloned_expr(a, clone);
            }
        }
        hir::BlockStmt::If(i) => rederive_cloned_if(i, clone),
        hir::BlockStmt::While(w) => {
            rederive_cloned_expr(&mut w.condition, clone);
            for s in &mut w.body {
                rederive_cloned_block_stmt(s, clone);
            }
        }
        hir::BlockStmt::For(f) => {
            rederive_cloned_expr(&mut f.iterable, clone);
            for s in &mut f.body {
                rederive_cloned_block_stmt(s, clone);
            }
        }
        hir::BlockStmt::ExprStmt(e) => rederive_cloned_expr(e, clone),
        _ => {}
    }
}

fn rederive_choice_set(cs: &mut hir::ChoiceSet, clone: CloneIds) {
    if let Some(id) = cs.gather_id {
        let derived = clone.id(id);
        cs.gather_id = Some(derived);
        cs.continuation.container_id = Some(derived);
    }
    if let Some(id) = cs.open.as_mut().and_then(|open| open.loose_end.as_mut()) {
        *id = clone.id(*id);
    }
    for choice in &mut cs.choices {
        if let Some(id) = choice.container_id {
            choice.container_id = Some(clone.id(id));
        }
        if let Some(c) = &mut choice.condition {
            rederive_cloned_expr(c, clone);
        }
        let regions = [
            &mut choice.start_content,
            &mut choice.bracket_content,
            &mut choice.inner_content,
        ];
        for content in regions.into_iter().flatten() {
            rederive_content(content, clone);
        }
        for tag in &mut choice.tags {
            rederive_parts_inner(&mut tag.parts, clone);
        }
        rederive_block_inner(&mut choice.body, clone);
    }
    for s in &mut cs.continuation.stmts {
        rederive_stmt_inner(s, clone);
    }
}

fn rederive_cloned_if(i: &mut hir::IfStmt, clone: CloneIds) {
    rederive_cloned_expr(&mut i.condition, clone);
    for s in &mut i.body {
        rederive_cloned_block_stmt(s, clone);
    }
    match &mut i.else_branch {
        Some(hir::ElseBranch::ElseIf(nested)) => rederive_cloned_if(nested, clone),
        Some(hir::ElseBranch::Else(stmts)) => {
            for s in stmts {
                rederive_cloned_block_stmt(s, clone);
            }
        }
        None => {}
    }
}

/// Re-derive `LambdaExpr::container_id`s in a cloned expression. Mirrors
/// [`stamp_lambdas_in_expr`]'s reachability, minus the structural walks a
/// clone can't contain (a fragment's statements go through
/// [`rederive_cloned_stmt`]).
fn rederive_cloned_expr(expr: &mut hir::Expr, clone: CloneIds) {
    match expr {
        hir::Expr::Lambda(l) => {
            if let Some(id) = l.container_id {
                l.container_id = Some(clone.id(id));
            }
            match &mut l.body {
                hir::LambdaBody::Expr(e) => rederive_cloned_expr(e, clone),
                hir::LambdaBody::Block { stmts, tail } => {
                    for s in stmts.iter_mut() {
                        rederive_cloned_block_stmt(s, clone);
                    }
                    if let Some(t) = tail {
                        rederive_cloned_expr(t, clone);
                    }
                }
            }
        }
        hir::Expr::Prefix(_, inner) | hir::Expr::Postfix(inner, _) => {
            rederive_cloned_expr(inner, clone);
        }
        hir::Expr::Infix(ie) => {
            rederive_cloned_expr(&mut ie.lhs, clone);
            rederive_cloned_expr(&mut ie.rhs, clone);
        }
        hir::Expr::Call(_, args) => {
            for a in args {
                rederive_cloned_expr(a, clone);
            }
        }
        hir::Expr::ArrayLiteral(a) => {
            for e in &mut a.elements {
                rederive_cloned_expr(e, clone);
            }
        }
        hir::Expr::MapLiteral(m) => {
            for (k, v) in &mut m.entries {
                rederive_cloned_expr(k, clone);
                rederive_cloned_expr(v, clone);
            }
        }
        hir::Expr::Index(idx) => {
            rederive_cloned_expr(&mut idx.base, clone);
            rederive_cloned_expr(&mut idx.index, clone);
        }
        hir::Expr::Range(r) => {
            rederive_cloned_expr(&mut r.start, clone);
            rederive_cloned_expr(&mut r.end, clone);
        }
        hir::Expr::StructLiteral(sl) => {
            for (_, v) in &mut sl.fields {
                rederive_cloned_expr(v, clone);
            }
        }
        hir::Expr::FieldAccess(fa) => rederive_cloned_expr(&mut fa.base, clone),
        hir::Expr::FnLiteral(fl) => {
            for a in &mut fl.args {
                rederive_cloned_expr(a, clone);
            }
        }
        hir::Expr::RefArg(ra) => rederive_cloned_expr(&mut ra.operand, clone),
        hir::Expr::String(s) => {
            for part in &mut s.parts {
                if let hir::StringPart::Interpolation(inner) = part {
                    rederive_cloned_expr(inner, clone);
                }
            }
        }
        hir::Expr::Fragment(stmts) => {
            for s in stmts {
                rederive_stmt_inner(s, clone);
            }
        }
        hir::Expr::Path(_)
        | hir::Expr::DivertTarget(_)
        | hir::Expr::ListLiteral(_)
        | hir::Expr::Int(_)
        | hir::Expr::Float(_)
        | hir::Expr::Bool(_)
        | hir::Expr::Null => {}
    }
}

// ─── Lambda stamping (issue #1727) ─────────────────────────────────────
//
// A lifted lambda's `DefinitionId` used to be minted independently in LIR
// lowering (`IdAllocator::alloc_lambda_address`), hashing a path built from
// the *live*, mutated `ctx.scope_path` — the same value the structural
// stamping above mirrors, one statement at a time, as it descends. That
// made a lambda nested inside a `Conditional`/`Sequence`/`ChoiceSet` body
// unreproducible from a fresh HIR-time walk, because nothing walked
// *expressions* at all.
//
// RULED 2026-08-02 (`docs/decision-log.md`): invert the direction. HIR
// mints the id here — using the exact same `scope_path` values the
// structural stamping above already tracks for exactly this reason — and
// `lir::lower::lambda::lower_lambda` only *consumes* `LambdaExpr::
// container_id`, never re-derives it. The functions below extend every
// `stamp_stmt`/`stamp_block` recursion site with an expression walk
// (mirroring `lir::lower::lambda::FreeScan`'s descent, minus binder
// tracking — a lambda's identity depends only on structural scope, never on
// which names are in scope) that finds and stamps every `Expr::Lambda`,
// including ones nested inside another lambda's own body.

/// Recursively stamp every `Expr::Lambda` reachable from `expr` — including
/// a lambda nested inside another lambda's body — with a content-derived
/// container id: `{scope_path}.#lambda-{source start offset}`, the exact
/// scheme `IdAllocator::alloc_lambda_address` used to derive independently.
fn stamp_lambdas_in_expr(
    expr: &mut hir::Expr,
    file: FileId,
    scope_path: &str,
    label_scope: &str,
    cx: &StampCx<'_>,
) {
    match expr {
        hir::Expr::Lambda(l) => stamp_lambda(l, file, scope_path, label_scope, cx),
        hir::Expr::Prefix(_, inner) | hir::Expr::Postfix(inner, _) => {
            stamp_lambdas_in_expr(inner, file, scope_path, label_scope, cx);
        }
        hir::Expr::Infix(ie) => {
            stamp_lambdas_in_expr(&mut ie.lhs, file, scope_path, label_scope, cx);
            stamp_lambdas_in_expr(&mut ie.rhs, file, scope_path, label_scope, cx);
        }
        hir::Expr::Call(_, args) => {
            for a in args {
                stamp_lambdas_in_expr(a, file, scope_path, label_scope, cx);
            }
        }
        hir::Expr::ArrayLiteral(a) => {
            for e in &mut a.elements {
                stamp_lambdas_in_expr(e, file, scope_path, label_scope, cx);
            }
        }
        hir::Expr::MapLiteral(m) => {
            for (k, v) in &mut m.entries {
                stamp_lambdas_in_expr(k, file, scope_path, label_scope, cx);
                stamp_lambdas_in_expr(v, file, scope_path, label_scope, cx);
            }
        }
        hir::Expr::Index(idx) => {
            stamp_lambdas_in_expr(&mut idx.base, file, scope_path, label_scope, cx);
            stamp_lambdas_in_expr(&mut idx.index, file, scope_path, label_scope, cx);
        }
        hir::Expr::Range(r) => {
            stamp_lambdas_in_expr(&mut r.start, file, scope_path, label_scope, cx);
            stamp_lambdas_in_expr(&mut r.end, file, scope_path, label_scope, cx);
        }
        hir::Expr::StructLiteral(sl) => {
            for (_, v) in &mut sl.fields {
                stamp_lambdas_in_expr(v, file, scope_path, label_scope, cx);
            }
        }
        hir::Expr::FieldAccess(fa) => {
            stamp_lambdas_in_expr(&mut fa.base, file, scope_path, label_scope, cx);
        }
        hir::Expr::FnLiteral(fl) => {
            for a in &mut fl.args {
                stamp_lambdas_in_expr(a, file, scope_path, label_scope, cx);
            }
        }
        hir::Expr::RefArg(ra) => {
            stamp_lambdas_in_expr(&mut ra.operand, file, scope_path, label_scope, cx);
        }
        hir::Expr::String(s) => {
            for part in &mut s.parts {
                if let hir::StringPart::Interpolation(inner) = part {
                    stamp_lambdas_in_expr(inner, file, scope_path, label_scope, cx);
                }
            }
        }
        // Block capture (issue #1839): a captured run's statements keep
        // their own `Stmt::Content`/`EndOfLine` shape and lower through the
        // ordinary per-statement path at the *current* `ctx.scope_path`,
        // unchanged (`lir::lower::expr`'s `Fragment` arm reuses `ctx`
        // as-is, never pushing a new scope). This fragment is its own
        // isolated statement list, not sharing the enclosing frame's
        // structural counters, so it gets fresh ones and a scope path of its
        // own (`StampCx::embedded_scope`): two fragments in one scope, like
        // `"{a|b}"` and `"{c|d}"`, must not mint the same ids.
        // `file` is threaded through (issue #2215) so that traversal still
        // gets the same same-file-preferred [`lookup_label_id`] lookup the
        // primary weave walk gets — see that function's doc for the
        // collision this closes. Note a top-level labeled
        // gather/choice/block is never itself one of `stmts` here:
        // `capture_block`'s terminator (`is_plain_content_line`,
        // `hir::lower_native::element`) stops the captured run at any
        // `CONTENT_LINE` bearing a `LABEL`/`CHOICE_POINT`/`DIVERT_STMT`/
        // `TUNNEL_CALL`, specifically so it can never be absorbed into a
        // `Stmt::LabeledBlock`/`Stmt::ChoiceSet`. A label only reaches this
        // arm transitively, through a captured plain content line's own
        // mid-line inline conditional/sequence — the same
        // `InlineConditional`/`InlineSequence` shape handled below, just
        // one level deeper.
        hir::Expr::Fragment(stmts) => {
            let own_scope = cx.embedded_scope(scope_path);
            let mut seq = 0;
            let mut cc = 0;
            let mut gc = 0;
            for s in stmts {
                stamp_stmt(
                    s,
                    file,
                    &own_scope,
                    label_scope,
                    cx,
                    &mut seq,
                    &mut cc,
                    &mut gc,
                );
            }
        }
        hir::Expr::Path(_)
        | hir::Expr::DivertTarget(_)
        | hir::Expr::ListLiteral(_)
        | hir::Expr::Int(_)
        | hir::Expr::Float(_)
        | hir::Expr::Bool(_)
        | hir::Expr::Null => {}
    }
}

/// Stamp `l.container_id` from its own source position, then recurse into
/// its body to stamp any lambda nested inside it. A nested lambda's own
/// scope path is the qualified path just minted for `l` — matching
/// `lir::lower::lambda::lower_lambda`'s child `LowerCtx::scope_path`, which
/// is set to exactly that string before lowering the outer lambda's body.
fn stamp_lambda(
    l: &mut hir::LambdaExpr,
    file: FileId,
    scope_path: &str,
    label_scope: &str,
    cx: &StampCx<'_>,
) {
    let offset = u32::from(l.ptr.text_range().start());
    let own_path = qualify(scope_path, &format!("#lambda-{offset}"));
    l.container_id = Some(alloc_address(&own_path));

    match &mut l.body {
        hir::LambdaBody::Expr(e) => stamp_lambdas_in_expr(e, file, &own_path, label_scope, cx),
        hir::LambdaBody::Block { stmts, tail } => {
            stamp_lambdas_in_block_stmts(stmts, file, &own_path, label_scope, cx);
            if let Some(t) = tail {
                stamp_lambdas_in_expr(t, file, &own_path, label_scope, cx);
            }
        }
    }
}

/// Walk a T1b `~ { … }` block-statement list for embedded lambdas.
/// `BlockStmt` never mutates `ctx.scope_path` in LIR lowering (its `If`/
/// `While`/`For` bodies are lexical scopes only, never LIR containers — see
/// the seam rule at `hir::Stmt::LogicBlock`'s doc), so every statement here
/// stamps at the *same* `scope_path` the caller passed in.
fn stamp_lambdas_in_block_stmts(
    stmts: &mut [hir::BlockStmt],
    file: FileId,
    scope_path: &str,
    label_scope: &str,
    cx: &StampCx<'_>,
) {
    for s in stmts {
        stamp_lambdas_in_block_stmt(s, file, scope_path, label_scope, cx);
    }
}

fn stamp_lambdas_in_block_stmt(
    stmt: &mut hir::BlockStmt,
    file: FileId,
    scope_path: &str,
    label_scope: &str,
    cx: &StampCx<'_>,
) {
    match stmt {
        hir::BlockStmt::TempDecl(t) => {
            if let Some(e) = &mut t.value {
                stamp_lambdas_in_expr(e, file, scope_path, label_scope, cx);
            }
        }
        hir::BlockStmt::Assignment(a) => {
            stamp_lambdas_in_expr(&mut a.target, file, scope_path, label_scope, cx);
            stamp_lambdas_in_expr(&mut a.value, file, scope_path, label_scope, cx);
        }
        hir::BlockStmt::Return(r) => {
            if let Some(e) = &mut r.value {
                stamp_lambdas_in_expr(e, file, scope_path, label_scope, cx);
            }
            for a in &mut r.onwards_args {
                stamp_lambdas_in_expr(a, file, scope_path, label_scope, cx);
            }
        }
        hir::BlockStmt::If(i) => stamp_lambdas_in_if_stmt(i, file, scope_path, label_scope, cx),
        hir::BlockStmt::While(w) => {
            stamp_lambdas_in_expr(&mut w.condition, file, scope_path, label_scope, cx);
            stamp_lambdas_in_block_stmts(&mut w.body, file, scope_path, label_scope, cx);
        }
        hir::BlockStmt::For(f) => {
            stamp_lambdas_in_expr(&mut f.iterable, file, scope_path, label_scope, cx);
            stamp_lambdas_in_block_stmts(&mut f.body, file, scope_path, label_scope, cx);
        }
        hir::BlockStmt::ExprStmt(e) => {
            stamp_lambdas_in_expr(e, file, scope_path, label_scope, cx);
        }
        hir::BlockStmt::Await(a) => {
            if let Some(c) = &mut a.condition {
                stamp_lambdas_in_expr(c, file, scope_path, label_scope, cx);
            }
        }
        hir::BlockStmt::Break(_) | hir::BlockStmt::Continue(_) => {}
    }
}

fn stamp_lambdas_in_if_stmt(
    i: &mut hir::IfStmt,
    file: FileId,
    scope_path: &str,
    label_scope: &str,
    cx: &StampCx<'_>,
) {
    stamp_lambdas_in_expr(&mut i.condition, file, scope_path, label_scope, cx);
    stamp_lambdas_in_block_stmts(&mut i.body, file, scope_path, label_scope, cx);
    match &mut i.else_branch {
        Some(hir::ElseBranch::ElseIf(nested)) => {
            stamp_lambdas_in_if_stmt(nested, file, scope_path, label_scope, cx);
        }
        Some(hir::ElseBranch::Else(stmts)) => {
            stamp_lambdas_in_block_stmts(stmts, file, scope_path, label_scope, cx);
        }
        None => {}
    }
}

/// Walk a `Content` line's interpolations/inline conditionals/inline
/// sequences/spans and tags for embedded lambdas.
fn stamp_lambdas_in_content(
    content: &mut hir::Content,
    file: FileId,
    scope_path: &str,
    label_scope: &str,
    cx: &StampCx<'_>,
) {
    for part in &mut content.parts {
        stamp_lambdas_in_content_part(part, file, scope_path, label_scope, cx);
    }
    for tag in &mut content.tags {
        for part in &mut tag.parts {
            stamp_lambdas_in_content_part(part, file, scope_path, label_scope, cx);
        }
    }
}

/// A content-embedded inline conditional/sequence (`ContentPart::
/// InlineConditional`/`InlineSequence`) leaves `ctx.scope_path` unchanged in
/// LIR lowering (`lir::lower::content::lower_content_part` never pushes a
/// scope for these, unlike the weave-statement `Stmt::Conditional`/
/// `Stmt::Sequence` forms that reuse the same `hir::Conditional`/`Sequence`
/// structs). Their branch bodies are not part of the enclosing frame's own
/// folded weave either, so each construct gets a scope path of its own
/// (`StampCx::embedded_scope`) and each branch fresh local counters under
/// it. Lowering reads the ids stamped here and never re-derives them.
///
/// `file` is threaded through the branch bodies' `stamp_stmt` calls (issue
/// #2215): native's annotated-brace family shares one grammar rule for a
/// `{if …}`/alternation block regardless of whether it sits on its own line
/// or is embedded mid-line in a `CONTENT_LINE` (`hir::lower_native::cond`'s
/// module doc), so a branch body reached only through this content-embedded
/// path can still contain a full `Stmt::ChoiceSet`/`Stmt::LabeledBlock` with
/// its own `(label)` — collision-prone exactly like the primary weave
/// walk's, see [`lookup_label_id`]'s doc.
fn stamp_lambdas_in_content_part(
    part: &mut hir::ContentPart,
    file: FileId,
    scope_path: &str,
    label_scope: &str,
    cx: &StampCx<'_>,
) {
    match part {
        hir::ContentPart::Interpolation(e) => {
            stamp_lambdas_in_expr(e, file, scope_path, label_scope, cx);
        }
        hir::ContentPart::InlineConditional(cond) => {
            if let hir::CondKind::Switch(e) = &mut cond.kind {
                stamp_lambdas_in_expr(e, file, scope_path, label_scope, cx);
            }
            let own_scope = cx.embedded_scope(scope_path);
            for (branch_idx, b) in cond.branches.iter_mut().enumerate() {
                if let Some(c) = &mut b.condition {
                    stamp_lambdas_in_expr(c, file, scope_path, label_scope, cx);
                }
                let branch_scope = format!("{own_scope}.{branch_idx}");
                let mut seq = 0;
                let mut cc = 0;
                let mut gc = 0;
                stamp_stmts(
                    &mut b.body.stmts,
                    file,
                    &branch_scope,
                    label_scope,
                    cx,
                    &mut seq,
                    &mut cc,
                    &mut gc,
                );
            }
        }
        hir::ContentPart::InlineSequence(seq) => {
            let own_scope = cx.embedded_scope(scope_path);
            seq.container_id = Some(alloc_address(&own_scope));
            for (branch_idx, b) in seq.branches.iter_mut().enumerate() {
                let branch_scope = format!("{own_scope}.{branch_idx}");
                let mut sc = 0;
                let mut cc = 0;
                let mut gc = 0;
                stamp_stmts(
                    &mut b.body.stmts,
                    file,
                    &branch_scope,
                    label_scope,
                    cx,
                    &mut sc,
                    &mut cc,
                    &mut gc,
                );
            }
        }
        hir::ContentPart::Span(span) => {
            for child in &mut span.children {
                stamp_lambdas_in_content_part(child, file, scope_path, label_scope, cx);
            }
        }
        hir::ContentPart::Text(_) | hir::ContentPart::Glue | hir::ContentPart::Spring => {}
    }
}

// ─── Helpers ──────────────────────────────────────────────────────────

/// Create a `DefinitionId` for a synthetic container from its scope path.
///
/// The LIR planner's `IdAllocator` mints the same id for the same path.
fn alloc_address(path: &str) -> DefinitionId {
    DefinitionId::from_path(DefinitionTag::Address, path)
}

/// Look up a labeled container in the analyzer's `SymbolIndex`.
///
/// Returns the analyzer-assigned `DefinitionId` for labels so that
/// diverts resolved by the analyzer point to the same container.
///
/// **File-scoped** (issue #2197 — see `lir::lower::lookup_container_id`'s
/// doc for the full collision this mirrors): M-2d
/// (`is_cross_declared_module_collision`) lets a same-name label/gather/
/// choice in two different *declared* modules coexist in `index.by_name`,
/// so an unscoped `.find()` can pick either one for *both* files stamping
/// a container of that name — silently minting the same `DefinitionId`
/// for two distinct containers. Preferring the entry declared in `file`
/// is the correct self-identity semantic regardless of module-visibility
/// policy.
///
/// Every call site (issue #2215) now has a real `FileId` in scope: the
/// primary weave walk (`stamp_block`/`stamp_stmt`) always did, and the
/// separate lambda-stamping traversal (`stamp_lambdas_in_expr`'s
/// `Fragment` arm, `stamp_lambdas_in_content_part`'s `InlineConditional`/
/// `InlineSequence` arms) now threads one through too — those call sites
/// share the exact same collision this function's file-scoped lookup
/// fixes, reachable through an explicitly *labeled* gather/choice/block
/// nested inside a content-embedded inline conditional/sequence (or, one
/// level deeper, inside such a construct's own mid-line inline
/// conditional/sequence when it sits within a block-capture's captured
/// content line — see the `Fragment` arm's own doc for why a labeled
/// container can never be a top-level statement of a capture), declared
/// identically in two *coexisting* declared modules (confirmed live via
/// the real production compile path, not merely theoretical — see the
/// `brink-test-harness` regression this issue adds).
fn lookup_label_id(index: &SymbolIndex, file: FileId, name: &str) -> Option<DefinitionId> {
    fn is_container(info: &SymbolInfo) -> bool {
        matches!(
            info.kind,
            SymbolKind::Knot | SymbolKind::Stitch | SymbolKind::Label
        )
    }
    index.by_name.get(name).and_then(|ids| {
        if let Some(id) = ids.iter().find(|&&id| {
            index
                .symbols
                .get(&id)
                .is_some_and(|info| is_container(info) && info.file == file)
        }) {
            return Some(*id);
        }
        ids.iter()
            .find(|&&id| index.symbols.get(&id).is_some_and(is_container))
            .copied()
    })
}

/// Qualify a name with a scope path prefix.
fn qualify(scope_path: &str, name: &str) -> String {
    if scope_path.is_empty() {
        name.to_string()
    } else {
        format!("{scope_path}.{name}")
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::panic)]

    use super::*;
    use crate::hir::{ContentPart, Stmt};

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
        let (root_content, _top_knots, _d1) = crate::hir::lower::lower_top_level(FileId(0), &tree);
        let (mut hir_file, _d2) = crate::hir::lower::lower_declarations(FileId(0), &tree);
        hir_file.root_content = root_content;

        let mut index = SymbolIndex::default();
        let label_id = alloc_address("opt");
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
                visibility: crate::symbols::Visibility::Public,
            },
        );

        let mut files = [(FileId(0), hir_file)];
        stamp_container_ids(&mut files, &index, &LookupMap::default());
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
}
