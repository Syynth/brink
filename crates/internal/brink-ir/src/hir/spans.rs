//! Best-effort source spans for HIR expression trees (issue #1492).
//!
//! ## Why this exists
//!
//! `brink-analyzer` records typing verdicts *beside* the HIR, in a
//! `(node → payload)` side table keyed by `(FileId, TextRange)` (the
//! `SideTable`/`NodeKey` pattern issue #1482 shipped). LIR lowering is one
//! of that table's ruled consumers — it must be able to reconstruct the
//! **same** key for the **same** node, from the same HIR, without depending
//! on `brink-analyzer` (`brink-ir` does not, and must not, depend on it).
//!
//! [`expr_span`] is that shared key derivation: one function, in the crate
//! both sides already depend on, so the two can never disagree about what
//! range identifies an expression.
//!
//! ## Own provenance first, subtree union as the fallback
//!
//! An expression that carries its own [`crate::Provenance`] — every
//! extension shape, and (since issue #1517) [`crate::InfixExpr`] — is keyed
//! by **that node's own range**, so it is separately addressable from every
//! other node in the tree.
//!
//! The variants with no provenance of their own — `Prefix`/`Postfix`,
//! `Call`, `String` interpolation, `Path`/`ListLiteral`, and the scalar
//! literals (`Int`, `Float`, `Bool`, `Null`) — fall back to the **union of
//! every range reachable in the subtree**, or `None` when the subtree
//! contains not a single ranged node. A consumer keying one of *those*
//! shapes still inherits the old caveats: a `None` span cannot be keyed at
//! all, and a wrapper can share a span with the operand it wraps (`-x`
//! spans exactly what `x` does).
//!
//! ### The collision issue #1517 removed
//!
//! Before infix nodes carried provenance, this function's union was the
//! *only* identity available for them, and a left-associative chain shared
//! it with its own left spine whenever the trailing operand contributed no
//! range (`some(a) or f() or 99` spanned exactly what `some(a) or f()`
//! did). The two ruled side-table consumers had to detect that collision
//! and drop both entries. They no longer do: an infix node's own range
//! strictly contains its left operand's, so a chain root and its spine are
//! always distinct keys.
//!
//! This is deliberately *not* a diagnostic anchor — `brink-analyzer`'s own
//! `expr_anchor` helpers stay the anchor policy (leftmost meaningful token).
//! This is an identity key, and it wants maximal coverage, not tightness.

use rowan::TextRange;

use crate::hir::types::{Expr, StringPart};

/// The node's own provenance range where it has one, else the union of
/// every source range reachable inside `expr` — `None` only when neither is
/// available.
///
/// See the module doc for the contract: this is an **identity key** for
/// side-table lookups. It is exact for a provenance-carrying node (every
/// extension shape, and [`Expr::Infix`]); for the remaining shapes it stays
/// best-effort, so a caller keying one of those must still treat `None` and
/// a collision with a wrapped operand as "no verdict".
#[must_use]
pub fn expr_span(expr: &Expr) -> Option<TextRange> {
    let mut span = None;
    match expr {
        // Internal-only (issue #1839): `Fragment` is never constructed from
        // surface syntax, so it has no source range of its own to key on —
        // no side-table consumer needs to address the fragment expression
        // itself independently of the `Call` it's an argument to. Same
        // "nothing to cover" leaf as the scalar literals it's grouped with.
        Expr::Int(_) | Expr::Float(_) | Expr::Bool(_) | Expr::Null | Expr::Fragment(_) => {}
        Expr::Path(p) | Expr::DivertTarget(p) => cover(&mut span, Some(p.range)),
        Expr::ListLiteral(items) => {
            for p in items {
                cover(&mut span, Some(p.range));
            }
        }
        Expr::String(s) => {
            for part in &s.parts {
                if let StringPart::Interpolation(inner) = part {
                    cover(&mut span, expr_span(inner));
                }
            }
        }
        Expr::Prefix(_, inner) | Expr::Postfix(inner, _) => cover(&mut span, expr_span(inner)),
        // An infix node's own range (issue #1517) — never the subtree
        // union, which is exactly what used to collide a chain with its own
        // left spine.
        Expr::Infix(ie) => return Some(ie.ptr.range),
        Expr::Call(path, args) => {
            cover(&mut span, Some(path.range));
            for a in args {
                cover(&mut span, expr_span(a));
            }
        }
        Expr::ArrayLiteral(a) => {
            cover(&mut span, Some(a.ptr.range));
            for e in &a.elements {
                cover(&mut span, expr_span(e));
            }
        }
        Expr::MapLiteral(m) => {
            cover(&mut span, Some(m.ptr.range));
            for (k, v) in &m.entries {
                cover(&mut span, expr_span(k));
                cover(&mut span, expr_span(v));
            }
        }
        Expr::Index(idx) => {
            cover(&mut span, Some(idx.ptr.range));
            cover(&mut span, expr_span(&idx.base));
            cover(&mut span, expr_span(&idx.index));
        }
        Expr::Range(r) => {
            cover(&mut span, Some(r.ptr.range));
            cover(&mut span, expr_span(&r.start));
            cover(&mut span, expr_span(&r.end));
        }
        Expr::StructLiteral(sl) => {
            cover(&mut span, Some(sl.ptr.range));
            for (_, v) in &sl.fields {
                cover(&mut span, expr_span(v));
            }
        }
        Expr::FieldAccess(fa) => {
            cover(&mut span, Some(fa.ptr.range));
            cover(&mut span, expr_span(&fa.base));
        }
        Expr::FnLiteral(fl) => {
            cover(&mut span, Some(fl.ptr.range));
            for a in &fl.args {
                cover(&mut span, expr_span(a));
            }
        }
        Expr::RefArg(ra) => {
            cover(&mut span, Some(ra.ptr.range));
            cover(&mut span, expr_span(&ra.operand));
        }
        // A lambda carries its own provenance (issue #1685), so this is an
        // exact identity key — the whole `|…| …` range, never the body's.
        Expr::Lambda(l) => cover(&mut span, Some(l.ptr.range)),
    }
    span
}

/// Widen `span` to also cover `next`, tolerating an absent side.
fn cover(span: &mut Option<TextRange>, next: Option<TextRange>) {
    let Some(next) = next else {
        return;
    };
    *span = Some(match *span {
        Some(current) => current.cover(next),
        None => next,
    });
}
