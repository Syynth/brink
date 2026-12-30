//! Which body a [`HirVisitor`] walk is in, and what inference knows about it.
//!
//! Inference keys its results by definition, and a temp's type by name within
//! one. A check that wants the type of a temp has to know the body it is in.
//! The checks that need this share one tracker, so that none of them can miss
//! a kind of body. Each used to keep its own copy, and every copy missed the
//! content before a file's first knot (issue #3767).
//!
//! [`HirVisitor`]: brink_ir::hir::visit::HirVisitor

use std::collections::BTreeMap;

use brink_format::DefinitionId;
use brink_ir::{FileId, Knot, LambdaExpr, Stitch, SymbolIndex, SymbolKind};

use crate::annotations;
use crate::infer::{BodyTypes, Ty, declared_lambdas_def_id, root_content_def_id};

/// The hooks are called from the visitor's own hooks of the same names.
pub(crate) struct BodyScope<'a> {
    file: FileId,
    index: &'a SymbolIndex,
    bodies: &'a BTreeMap<DefinitionId, BodyTypes>,
    knot_name: Option<String>,
    /// The knot being walked, or the file's root content outside any knot.
    /// `None` inside a declaration's initializer.
    outer: Option<&'a BodyTypes>,
    /// Takes priority over the knot it is in.
    stitch: Option<&'a BodyTypes>,
    /// One frame per open lambda, innermost last. Takes priority over both, so
    /// that a lambda's own names hide same-named temps outside it (issue #2773).
    lambdas: Vec<BTreeMap<String, Ty>>,
}

impl<'a> BodyScope<'a> {
    pub(crate) fn new(
        file: FileId,
        index: &'a SymbolIndex,
        bodies: &'a BTreeMap<DefinitionId, BodyTypes>,
    ) -> Self {
        Self {
            file,
            index,
            bodies,
            knot_name: None,
            outer: bodies.get(&root_content_def_id(file)),
            stitch: None,
            lambdas: Vec::new(),
        }
    }

    fn lookup(&self, kind: SymbolKind, name: &str) -> Option<&'a BodyTypes> {
        annotations::def_id_for(self.index, self.file, kind, name)
            .and_then(|id| self.bodies.get(&id))
    }

    pub(crate) fn enter_knot(&mut self, knot: &Knot) {
        // `symbol_kind`, because a stitch outside any knot is walked as a knot
        // but indexed as a stitch (issue #626).
        self.outer = self.lookup(knot.symbol_kind(), &knot.name.text);
        self.knot_name = Some(knot.name.text.clone());
    }

    pub(crate) fn exit_knot(&mut self) {
        self.outer = self.bodies.get(&root_content_def_id(self.file));
        self.knot_name = None;
    }

    pub(crate) fn enter_stitch(&mut self, stitch: &Stitch) {
        self.stitch = self.knot_name.as_ref().and_then(|knot| {
            // Stitches are indexed as `knot.stitch`.
            let qualified = format!("{knot}.{}", stitch.name.text);
            self.lookup(SymbolKind::Stitch, &qualified)
        });
    }

    pub(crate) fn exit_stitch(&mut self) {
        self.stitch = None;
    }

    /// A `VAR` or `CONST` initializer. These are walked after every body, so
    /// nothing needs restoring.
    pub(crate) fn enter_decl(&mut self) {
        self.outer = self.bodies.get(&declared_lambdas_def_id(self.file));
        self.stitch = None;
        self.knot_name = None;
    }

    pub(crate) fn enter_lambda(&mut self, lambda: &LambdaExpr) {
        let pruned = crate::structs::pruned_locals_for_lambda(
            lambda,
            self.index,
            self.locals(),
            self.body(),
        );
        self.lambdas.push(pruned);
    }

    pub(crate) fn exit_lambda(&mut self) {
        self.lambdas.pop();
    }

    /// The innermost knot, stitch or root content's own inference result.
    pub(crate) fn body(&self) -> Option<&'a BodyTypes> {
        self.stitch.or(self.outer)
    }

    /// The types of the temps and params visible here, by name.
    pub(crate) fn locals(&self) -> Option<&BTreeMap<String, Ty>> {
        self.lambdas
            .last()
            .or_else(|| self.body().map(|b| &b.locals))
    }
}
