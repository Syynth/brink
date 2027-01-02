//! Per-scope LIR chunks with chunk-local (symbolic) name references (FG-4c,
//! #817 — `docs/fine-grained-salsa-proposal.md` §5 + the
//! three-resolution-moments appendix).
//!
//! Lowering no longer threads a single shared
//! [`NameTable`](super::context::NameTable) through the whole container tree.
//! Instead each top-level scope (one file's root-level content, or a whole
//! knot subtree) is lowered against its **own** fresh `NameTable`, producing
//! a self-contained
//! [`ScopeChunk`]: a slice of the container tree whose `NameId`s index the
//! chunk's *own* owned `local_names` table rather than a project-wide one.
//!
//! A chunk is therefore the LIR analogue of FG-4b's `ContainerChunk`: its
//! name references are symbolic (the strings are owned by the chunk, the
//! content *is* the address) and it depends on no shared mutable state, so it
//! is memoizable in isolation (the FG-4d win this representation exists to
//! unlock). The whole-project **assembly** step ([`assemble_scopes`]) is the
//! LIR analogue of FG-4b's link phase: it merges every chunk's local names
//! into the project name table in deterministic walk order and *relocates*
//! each chunk's local `NameId`s to their assembled positions
//! ([`walk_container`] / [`walk_stmts`]), yielding today's whole-project
//! [`lir::Container`](super::lir::Container). The relocation erases itself —
//! a merged name table built in the fixed decls-then-walk order is
//! byte-identical to the one the old shared-table walk produced.
//!
//! History-independence (the FG-4d gate): a chunk's local table lists the
//! strings it references in first-occurrence walk order, and the merge is a
//! pure dedup over that order — both content-derived, never allocation-history
//! derived. Assembling the chunks in the same order the tree is walked
//! reproduces the project name table exactly whether a chunk was freshly
//! lowered or (in a future incremental world) reused from cache.

use brink_format::NameId;

use super::context::NameTable;
use super::lir;
use super::walk::{Visitor, walk_container, walk_stmts};

/// One lowered top-level scope, self-contained w.r.t. names.
///
/// `body`/`children` carry `NameId`s that index this chunk's own
/// [`local_names`](Self::local_names), *not* the assembled project name
/// table. [`assemble_scopes`] relocates them.
///
/// A **root-content** chunk (one file's top-level content) carries that
/// file's top-level `body` statements and its inline `children`
/// (sequence/choice/gather containers created while lowering that body). A
/// **knot** chunk carries an empty `body` and a single-element `children`
/// holding the knot container (with its stitches and inline children nested
/// inside). Both shapes flatten into the root container by the assembler in
/// exactly the order the old `lower_root` appended them.
#[derive(Clone, Default)]
pub struct ScopeChunk {
    pub body: Vec<lir::Stmt>,
    pub children: Vec<lir::Container>,
    /// The chunk's owned name strings, in first-occurrence walk order. Local
    /// `NameId(i)` refers to `local_names[i]`.
    pub local_names: Vec<String>,
}

impl ScopeChunk {
    /// A root-content chunk: a file's top-level `body` + its inline
    /// `children`, plus the local names collected while lowering them.
    pub fn root_content(
        body: Vec<lir::Stmt>,
        children: Vec<lir::Container>,
        local_names: Vec<String>,
    ) -> Self {
        Self {
            body,
            children,
            local_names,
        }
    }

    /// A knot chunk: the lowered knot container (stitches + inline children
    /// nested) plus the names collected while lowering the whole subtree.
    ///
    /// `lifted` carries the lambda-lifted function containers synthesized
    /// while lowering that subtree (issue #1709). They are *siblings* of the
    /// knot, not children of it — a lifted function is entered only through
    /// its own fn value, so it belongs at top level next to the project's
    /// function knots (see `lower::lambda`'s module doc). Appending them
    /// after the knot leaves the assembled root-children order for every
    /// lambda-free project byte-identical.
    pub fn knot(
        container: lir::Container,
        lifted: Vec<lir::Container>,
        local_names: Vec<String>,
    ) -> Self {
        let mut children = Vec::with_capacity(1 + lifted.len());
        children.push(container);
        children.extend(lifted);
        Self {
            body: Vec::new(),
            children,
            local_names,
        }
    }
}

/// Merge every chunk's `local_names` into `names` (the project table, already
/// seeded with declaration/struct names) in walk order, relocate each chunk's
/// local `NameId`s to their assembled positions, and flatten the chunks into
/// the root container's `body`/`children`.
///
/// The merge is a pure first-occurrence dedup, so a string a chunk references
/// that was already interned (by decls, structs, or an earlier chunk) keeps
/// its earlier assembled id — exactly what the old single shared-table walk
/// did, hence byte-identical.
pub(super) fn assemble_scopes(
    chunks: Vec<ScopeChunk>,
    names: &mut NameTable,
) -> (Vec<lir::Stmt>, Vec<lir::Container>) {
    let mut body = Vec::new();
    let mut children = Vec::new();

    for mut chunk in chunks {
        // Relocation table: local NameId -> assembled NameId.
        let assembled = chunk.local_names.iter().map(|s| names.intern(s));
        let mut relocate = Relocate(assembled.collect());

        walk_stmts(&mut chunk.body, &mut relocate);
        for c in &mut chunk.children {
            walk_container(c, &mut relocate);
        }

        body.extend(chunk.body);
        children.append(&mut chunk.children);
    }

    (body, children)
}

// ─── Name-id relocation ─────────────────────────────────────────────

/// Moves each chunk-local `NameId` to its assembled position, which is at its
/// index in here.
struct Relocate(Vec<NameId>);

impl Visitor for Relocate {
    fn name(&mut self, name: &mut NameId) {
        if let Some(assembled) = self.0.get(name.0 as usize) {
            *name = *assembled;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::walk::walk_expr;
    use super::*;
    use brink_format::NameId;

    /// A placeholder `Provenance` for fixture `lir::Stmt`s in this module's
    /// tests — the remap machinery under test never reads it, only the
    /// `NameId`s it relocates.
    fn test_provenance() -> crate::Provenance {
        crate::Provenance::synthetic(crate::NodeClass::Stmt, rowan::TextRange::empty(0.into()))
    }

    #[test]
    fn relocate_maps_local_to_assembled() {
        let mut relocate = Relocate(vec![NameId(5), NameId(2), NameId(9)]);
        let mut id = NameId(1);
        relocate.name(&mut id);
        assert_eq!(id, NameId(2));
    }

    #[test]
    fn remap_rewrites_nested_name_ids() {
        // Local names [greeting, field] -> assembled [7, 3].
        let mut relocate = Relocate(vec![NameId(7), NameId(3)]);
        let mut expr = lir::ExprKind::Infix(
            Box::new(lir::ExprKind::GetTemp(0, NameId(0)).at(test_provenance())),
            crate::InfixOp::Add,
            Box::new(
                lir::ExprKind::RecordGet {
                    base: Box::new(lir::ExprKind::GetTemp(1, NameId(0)).at(test_provenance())),
                    field: NameId(1),
                    static_offset: None,
                }
                .at(test_provenance()),
            ),
        )
        .at(test_provenance());
        walk_expr(&mut expr, &mut relocate);
        let (l, r) = match &expr.kind {
            lir::ExprKind::Infix(l, _, r) => Some((l, r)),
            _ => None,
        }
        .expect("expected infix");
        assert!(matches!(l.kind, lir::ExprKind::GetTemp(0, NameId(7))));
        let (base, field) = match &r.kind {
            lir::ExprKind::RecordGet { base, field, .. } => Some((base, field)),
            _ => None,
        }
        .expect("expected record get");
        assert!(matches!(base.kind, lir::ExprKind::GetTemp(1, NameId(7))));
        assert_eq!(*field, NameId(3));
    }

    #[test]
    fn assemble_dedups_against_existing_table() {
        let mut names = NameTable::new();
        let pre = names.intern("existing"); // NameId(0)

        let chunk = ScopeChunk::root_content(
            vec![lir::Stmt::new(
                lir::StmtKind::DeclareTemp {
                    slot: 0,
                    name: NameId(1), // local -> "fresh"
                    value: Some(lir::ExprKind::GetTemp(0, NameId(0)).at(test_provenance())), // local -> "existing"
                    synthetic: false,
                },
                test_provenance(),
            )],
            Vec::new(),
            vec!["existing".to_string(), "fresh".to_string()],
        );

        let (mut body, children) = assemble_scopes(vec![chunk], &mut names);
        assert!(children.is_empty());

        // "existing" deduped to its prior id; "fresh" got a new one after it.
        let entries = names.into_entries();
        assert_eq!(entries, vec!["existing".to_string(), "fresh".to_string()]);
        assert_eq!(pre, NameId(0));

        let (name, value) = match body.remove(0).kind {
            lir::StmtKind::DeclareTemp { name, value, .. } => Some((name, value)),
            _ => None,
        }
        .expect("expected declare temp");
        assert_eq!(name, NameId(1)); // "fresh"
        assert!(matches!(
            value.map(|v| v.kind),
            Some(lir::ExprKind::GetTemp(0, NameId(0)))
        )); // "existing"
    }
}
