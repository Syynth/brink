//! [`project_manifest`]: derive a [`SymbolManifest`] from an already-lowered
//! [`HirFile`] (B0.4, `docs/hir-admission-contract.md` Q3(b),
//! `docs/b0-sequencing.md` §B0.4, issue #1173).
//!
//! Before this pass existed, a frontend built the `HirFile` body and the
//! `SymbolManifest` as two independent, hand-kept-consistent artifacts
//! (D3, `docs/hir-admission-contract.md` §3) — every declared symbol, every
//! local, every unresolved reference had to be pushed to *both* the HIR tree
//! and the manifest, by hand, at the exact point of construction, and
//! nothing ever cross-checked that they agreed. `project_manifest` deletes
//! that obligation: given a well-formed `HirFile`, it derives the *entire*
//! `SymbolManifest` structurally. A frontend that emits correct HIR can no
//! longer emit an inconsistent manifest, because it never emits a manifest
//! at all — the pipeline projects one.
//!
//! # Design notes (judgment calls — see the B0.4 gate report)
//!
//! - **Per-reference scope, without a stored field.** The contract's named
//!   gap (Q3(b): "the gap is per-reference scope context") is closed by
//!   *structural derivation*, not by adding a `scope` field to every `Expr`.
//!   [`Scope`] is `{knot, stitch}` — exactly the two container levels the
//!   admission contract fixes for v1 (Q4(b)) — so a depth-bounded walk that
//!   tracks "which knot/stitch am I structurally inside" while descending
//!   the tree recovers the same scope the original interleaved lowering
//!   computed from `LowerScope::current_knot`/`current_stitch`. This is the
//!   same technique `brink_analyzer::admission`'s `Collector` already uses
//!   for its `prefix` string (proven correct: the B0.3 corpus-wide
//!   admission-clean gate is green against it) — this walker mirrors that
//!   one's traversal shape, extended to build manifest entries instead of
//!   just validating ranges.
//! - **Declaration-metadata fields are additive HIR fields, not
//!   re-derived.** `visibility`/`was`/`doc` (and, for `EXTERNAL`, per-param
//!   names) are computed at lowering time from a declaration's own local
//!   directive/`///`-comment syntax — there is no way to recover *which*
//!   directive attaches to *which* declaration from `HirFile.visibility`/
//!   `was_directives` alone (those are flat, file-level occurrence lists
//!   for the dialect gate, carrying no back-pointer to a declaration). So
//!   B0.4 added `doc`/`visibility`/`was` fields directly to `Knot`, `Stitch`,
//!   `VarDecl`, `ConstDecl`, `ListDecl`, `StructDecl` (visibility only —
//!   `STRUCT` never parses a `#@was`), `ExternalDecl` (plus `params`,
//!   replacing the name-losing `param_count: u8` as the manifest's source).
//! - **Vec order is NOT asserted byte-identical to the legacy manifest for
//!   `unresolved`/`locals`/`labels`.** The legacy interleaved lowering has
//!   at least two accidental orderings baked into its recursion (root
//!   content's refs land *last*, after every knot's; a knot's *stitches*'
//!   refs land before the knot's *own* body's) that are artifacts of
//!   `lower_knot_body`'s call sequencing, not a documented contract, and
//!   nothing downstream keys off manifest vector position (resolution joins
//!   by range/name — see `resolve.rs`'s `lookup_local_in_scope`, which
//!   picks the closest-*preceding* local by `range.start()`, not vector
//!   index). This walker uses natural top-down structural order instead.
//!   The differential burn-in test
//!   (`crates/internal/brink-test-harness/tests/integration/b04_manifest_burn_in.rs`)
//!   compares those three fields order-insensitively (sorted by range) and
//!   every other field (which *does* provably match legacy order — see that
//!   test's module doc) byte-for-byte.

use std::collections::BTreeMap;

use rowan::TextRange;

use crate::hir::{
    Block, BlockStmt, Choice, ChoiceSet, CondKind, Conditional, Content, ContentPart, DivertPath,
    DivertTarget, ElseBranch, ForStmt, HirFile, IfStmt, Knot, LambdaBody, LambdaExpr, LogicBlock,
    LogicBlockScope, Param, Path, PrefixOp, Return, ReturnKind, Sequence, Stmt, StringPart, Tag,
    WhileStmt,
};
use crate::host_manifest::DocBlock;
use crate::{Expr, ParamInfo, Scope, SymbolKind, VisibilityMark};

use super::{DeclaredSymbol, LocalSymbol, RefKind, SymbolManifest, UnresolvedRef};

/// Derive the [`SymbolManifest`] a well-formed `HirFile` implies.
///
/// See the module doc for the design rationale. This function never emits
/// diagnostics — a `HirFile` handed to it is assumed already lowered
/// (diagnostics are the frontend's problem, not the projection's).
#[must_use]
pub fn project_manifest(hir: &HirFile) -> SymbolManifest {
    let mut p = Projector::default();

    // Root content precedes the first knot — no knot/stitch scope prefix,
    // same carve-out `brink_analyzer::admission`'s walker uses.
    p.walk_block(&hir.root_content, None, None);

    for v in &hir.variables {
        p.declare(
            SymbolKind::Variable,
            v.name.text.clone(),
            v.name.range,
            Vec::new(),
            None,
            v.visibility,
            v.was.clone(),
            v.doc.clone(),
        );
        // Issue #2249: `VAR`'s TM-2 annotation, same as a struct field's
        // (see the `hir.structs` loop below) — no HIR reference registered
        // for it anywhere until now.
        if let Some(ann) = &v.annotation {
            p.walk_type_annotation(ann, None, None);
        }
        p.walk_expr(&v.value, None, None);
    }
    for c in &hir.constants {
        p.declare(
            SymbolKind::Constant,
            c.name.text.clone(),
            c.name.range,
            Vec::new(),
            None,
            c.visibility,
            c.was.clone(),
            c.doc.clone(),
        );
        if is_plain_value(&c.value) {
            let at = c.name.range.start();
            p.manifest.constant_values.insert(at, c.value.clone());
        }
        if let Some(ann) = &c.annotation {
            p.walk_type_annotation(ann, None, None);
        }
        p.walk_expr(&c.value, None, None);
    }
    for l in &hir.lists {
        p.declare(
            SymbolKind::List,
            l.name.text.clone(),
            l.name.range,
            Vec::new(),
            None,
            l.visibility,
            l.was.clone(),
            l.doc.clone(),
        );
        for m in &l.members {
            let qualified = format!("{}.{}", l.name.text, m.name.text);
            p.manifest.list_items.push(DeclaredSymbol {
                name: qualified,
                range: m.name.range,
                params: Vec::new(),
                detail: None,
                // An item can be used wherever its list can (#3917).
                visibility: l.visibility,
                was: None,
            });
        }
    }
    for s in &hir.structs {
        p.declare(
            SymbolKind::Struct,
            s.name.text.clone(),
            s.name.range,
            Vec::new(),
            None,
            s.visibility,
            None,
            s.doc.clone(),
        );
        // Issue #2249: a field's own TM-2 type annotation is a nominal
        // grammar that has no HIR reference registered elsewhere — unlike
        // a construction literal's shape name (`RefKind::Struct`, issue
        // #2246), `brink_frontend_ink::types` takes no `sink`, so nothing upstream
        // of this projection ever saw it as a "reference" at all. Walking
        // it here (rather than leaving it for `brink-ir::lir::lower`'s own
        // `decls::lookup_global`/`ShapeTable::resolve` primitive to
        // re-derive) is exactly what lets that lowering-side duplicate be
        // deleted in favor of consuming `brink-analyzer`'s recorded
        // resolution — see `RefKind::Type`'s own doc.
        for f in &s.fields {
            p.walk_type_annotation(&f.ty, None, None);
        }
    }
    for e in &hir.externals {
        p.declare(
            SymbolKind::External,
            e.name.text.clone(),
            e.name.range,
            e.params.clone(),
            None,
            e.visibility,
            e.was.clone(),
            e.doc.clone(),
        );
    }
    // `hir.includes`: `IncludeSite` carries no manifest entry (F-A — the
    // manifest has no `includes` bucket; the analyzer reads `HirFile`
    // directly for INCLUDE-graph wiring).

    for knot in &hir.knots {
        p.project_knot(knot);
    }

    p.manifest
}

// ─── The projector ──────────────────────────────────────────────────

#[derive(Default)]
struct Projector {
    manifest: SymbolManifest,
    /// The open blocks, loops and lambdas, innermost last, each with the
    /// variables that it has declared so far. They open and close where
    /// lowering's do (`LowerCtx::block_scopes`).
    blocks: Vec<Vec<(String, u32)>>,
    /// How many block variables there are so far, by knot, stitch and name.
    block_variables: BTreeMap<(Option<String>, Option<String>, String), u32>,
}

/// How long a variable lives.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Lifetime {
    /// As long as its knot or stitch: a parameter or an ink `~ temp`.
    Frame,
    /// Until the block, loop or lambda that declares it ends.
    Block,
}

impl Projector {
    fn scope_of(knot: Option<&str>, stitch: Option<&str>) -> Scope {
        Scope {
            knot: knot.map(str::to_string),
            stitch: stitch.map(str::to_string),
        }
    }

    fn qualify_label(knot: Option<&str>, stitch: Option<&str>, label: &str) -> String {
        match (knot, stitch) {
            (Some(k), Some(s)) => format!("{k}.{s}.{label}"),
            (Some(k), None) => format!("{k}.{label}"),
            _ => label.to_string(),
        }
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "mirrors EffectSink::declare_full's shape"
    )]
    fn declare(
        &mut self,
        kind: SymbolKind,
        name: String,
        range: TextRange,
        params: Vec<ParamInfo>,
        detail: Option<String>,
        visibility: Option<VisibilityMark>,
        was: Option<(String, TextRange)>,
        doc: Option<DocBlock>,
    ) {
        if let Some(doc) = doc {
            self.manifest.docs.insert((kind, name.clone()), doc);
        }
        let sym = DeclaredSymbol {
            name,
            range,
            params,
            detail,
            visibility,
            was,
        };
        match kind {
            SymbolKind::Knot => self.manifest.knots.push(sym),
            SymbolKind::Stitch => self.manifest.stitches.push(sym),
            SymbolKind::Variable => self.manifest.variables.push(sym),
            SymbolKind::Constant => self.manifest.constants.push(sym),
            SymbolKind::List => self.manifest.lists.push(sym),
            SymbolKind::Struct => self.manifest.structs.push(sym),
            SymbolKind::External => self.manifest.externals.push(sym),
            SymbolKind::Label => self.manifest.labels.push(sym),
            SymbolKind::ListItem => self.manifest.list_items.push(sym),
            // Param/Temp are never declared this way (see `push_local`).
            SymbolKind::Param | SymbolKind::Temp => {}
        }
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "mirrors declare's shape (issue #2287: module_qualified is a plain \
                  positional passthrough, not a new structural concern)"
    )]
    fn push_ref(
        &mut self,
        path: String,
        range: TextRange,
        kind: RefKind,
        knot: Option<&str>,
        stitch: Option<&str>,
        arg_count: Option<usize>,
        module_qualified: bool,
    ) {
        // Mirrors `EffectSink::add_unresolved`'s empty-path guard — a
        // malformed parse can yield an empty path/identifier.
        if path.is_empty() {
            return;
        }
        // `y.field` is a use of `y`.
        let head = path.split('.').next().unwrap_or(&path);
        let block_binding = (!module_qualified)
            .then(|| self.block_binding(head))
            .flatten();
        self.manifest.unresolved.push(UnresolvedRef {
            path,
            range,
            kind,
            scope: Self::scope_of(knot, stitch),
            arg_count,
            module_qualified,
            block_binding,
        });
    }

    /// [`Self::push_ref`] for an ordinary (never module-qualified) `Path`
    /// reference — every ref kind except a divert target, which is the only
    /// one that can carry `::` (see [`divert_path_text`]). Shrinks
    /// `walk_expr`'s repeated 7-argument calls back to one line each.
    fn push_path_ref(
        &mut self,
        path: &Path,
        kind: RefKind,
        knot: Option<&str>,
        stitch: Option<&str>,
        arg_count: Option<usize>,
    ) {
        self.push_ref(
            path_text(path),
            path.range,
            kind,
            knot,
            stitch,
            arg_count,
            false,
        );
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "mirrors declare's shape (issue #530: annotation is a plain \
                  positional passthrough, not a new structural concern)"
    )]
    fn push_local(
        &mut self,
        name: String,
        range: TextRange,
        kind: SymbolKind,
        knot: Option<&str>,
        stitch: Option<&str>,
        param_detail: Option<ParamInfo>,
        annotation: Option<crate::TypeExpr>,
        lifetime: Lifetime,
    ) {
        let scope = Self::scope_of(knot, stitch);
        let binding = match lifetime {
            Lifetime::Frame => 0,
            Lifetime::Block => {
                let key = (scope.knot.clone(), scope.stitch.clone(), name.clone());
                let count = self.block_variables.entry(key).or_default();
                *count += 1;
                *count
            }
        };
        if lifetime == Lifetime::Block
            && let Some(block) = self.blocks.last_mut()
        {
            block.push((name.clone(), binding));
        }
        self.manifest.locals.push(LocalSymbol {
            name,
            range,
            scope,
            kind,
            param_detail,
            annotation,
            binding,
        });
    }

    /// The [`LocalSymbol::binding`] of the block variable that `name` means
    /// here. The same search as `LowerCtx::lookup_block_local`.
    fn block_binding(&self, name: &str) -> Option<u32> {
        self.blocks
            .iter()
            .rev()
            .flat_map(|block| block.iter().rev())
            .find(|(declared, _)| declared == name)
            .map(|(_, binding)| *binding)
    }

    fn open_block(&mut self) {
        self.blocks.push(Vec::new());
    }

    fn close_block(&mut self) {
        self.blocks.pop();
    }

    /// Register a TM-2 [`crate::TypeExpr`] annotation's bare nominal leaf
    /// name as an unresolved [`RefKind::Type`] reference (issue #2249): a
    /// struct field's declared type, or a `VAR`/`CONST`/`temp` annotation.
    ///
    /// Every `Named` leaf is registered, at any depth: `Guest` in `Guest`,
    /// `Array<Guest>`, `Map<K, Guest>` and `fn(Guest): R` alike (#2992),
    /// the same tree `annotations::check_one`'s E061 walks. A generic's or
    /// function type's own head (`Array`, `fn`) is a grammar keyword, never
    /// a declared symbol, so it registers nothing; a leaf that names no
    /// struct (`int`, a list name) resolves to nothing, as it always has.
    fn walk_type_annotation(
        &mut self,
        ty: &crate::TypeExpr,
        knot: Option<&str>,
        stitch: Option<&str>,
    ) {
        match ty {
            crate::TypeExpr::Named { name, range } => {
                self.push_ref(
                    name.clone(),
                    *range,
                    RefKind::Type,
                    knot,
                    stitch,
                    None,
                    false,
                );
            }
            crate::TypeExpr::Generic { args, .. } => {
                for arg in args {
                    self.walk_type_annotation(arg, knot, stitch);
                }
            }
            crate::TypeExpr::Fn { params, ret, .. } => {
                for param in params {
                    self.walk_type_annotation(param, knot, stitch);
                }
                self.walk_type_annotation(ret, knot, stitch);
            }
        }
    }

    fn push_label(&mut self, name: String, range: TextRange) {
        self.manifest.labels.push(DeclaredSymbol {
            name,
            range,
            params: Vec::new(),
            detail: None,
            visibility: None,
            was: None,
        });
    }

    // ─── Containers ─────────────────────────────────────────────────

    fn project_knot(&mut self, knot: &Knot) {
        let bucket = knot.symbol_kind();
        let detail = if knot.is_function {
            Some("function".to_owned())
        } else {
            None
        };
        self.declare(
            bucket,
            knot.name.text.clone(),
            knot.name.range,
            param_infos(&knot.params),
            detail,
            knot.visibility,
            knot.was.clone(),
            knot.doc.clone(),
        );

        // A container's own params are scoped under its own name as
        // `current_knot` — true for a real knot *and* for a promoted
        // top-level stitch (`lower_top_level_stitch` sets
        // `scope.current_knot = Some(name_text)` before registering its
        // params as locals, exactly like `lower_knot`).
        for param in &knot.params {
            self.push_local(
                param.name.text.clone(),
                param.name.range,
                SymbolKind::Param,
                Some(knot.name.text.as_str()),
                None,
                Some(param_info(param)),
                param.annotation.clone(),
                Lifetime::Frame,
            );
            // Issue #2272: a param's own TM-2 annotation is a nominal
            // grammar reference in exactly the same sense as a `VAR`/
            // `CONST`/struct-field annotation (issue #2249's own
            // `walk_type_annotation` sites, above) — `push_local` above
            // only records the annotation as `LocalSymbol.annotation` (a
            // side-table field consumed by `signature()`'s firewall), it
            // never registers an HIR reference for it, so a struct used
            // only as a parameter type read as unreferenced by the symbol
            // index (goto-def/rename/find-references all missed it).
            if let Some(ann) = &param.annotation {
                self.walk_type_annotation(ann, Some(&knot.name.text), None);
            }
        }
        // Issue #2272: the knot/function-header return-type annotation
        // (`Knot::return_type`, TM-2 `): type ===`) — same gap as the param
        // loop just above, but for the one TM-2 annotation site
        // `project_manifest` never walked at all until now (unlike a
        // param's, which was at least stored, just not referenced).
        if let Some(rt) = &knot.return_type {
            self.walk_type_annotation(rt, Some(&knot.name.text), None);
        }

        self.walk_block(&knot.body, Some(&knot.name.text), None);

        for st in &knot.stitches {
            let qualified = format!("{}.{}", knot.name.text, st.name.text);
            self.declare(
                SymbolKind::Stitch,
                qualified,
                st.name.range,
                param_infos(&st.params),
                None,
                st.visibility,
                st.was.clone(),
                st.doc.clone(),
            );
            for param in &st.params {
                self.push_local(
                    param.name.text.clone(),
                    param.name.range,
                    SymbolKind::Param,
                    Some(knot.name.text.as_str()),
                    Some(st.name.text.as_str()),
                    Some(param_info(param)),
                    param.annotation.clone(),
                    Lifetime::Frame,
                );
                // Issue #2272: same param-annotation registration as a
                // knot-level param above, scoped under this stitch.
                if let Some(ann) = &param.annotation {
                    self.walk_type_annotation(ann, Some(&knot.name.text), Some(&st.name.text));
                }
            }
            // Issue #2272: a stitch's own return-type annotation — same
            // gap as the knot's above.
            if let Some(rt) = &st.return_type {
                self.walk_type_annotation(rt, Some(&knot.name.text), Some(&st.name.text));
            }
            self.walk_block(&st.body, Some(&knot.name.text), Some(&st.name.text));
        }
    }

    // ─── Blocks / statements (mirrors `brink_analyzer::admission`'s
    // `Collector` traversal shape) ────────────────────────────────────

    fn walk_block(&mut self, block: &Block, knot: Option<&str>, stitch: Option<&str>) {
        if let Some(name) = &block.label {
            let qualified = Self::qualify_label(knot, stitch, &name.text);
            self.push_label(qualified, name.range);
        }
        let open = self.blocks.len();
        for stmt in &block.stmts {
            self.walk_stmt(stmt, knot, stitch);
        }
        // A block that is split around its text (`LogicBlockScope::Opens`) ends
        // with the one that it is in.
        self.blocks.truncate(open);
    }

    fn walk_stmt(&mut self, stmt: &Stmt, knot: Option<&str>, stitch: Option<&str>) {
        match stmt {
            Stmt::Content(c) => self.walk_content(c, knot, stitch),
            Stmt::Divert(d) => self.walk_divert_target(&d.target, knot, stitch),
            Stmt::TunnelCall(t) => {
                for target in &t.targets {
                    self.walk_divert_target(target, knot, stitch);
                }
            }
            Stmt::ThreadStart(t) => self.walk_divert_target(&t.target, knot, stitch),
            Stmt::TempDecl(t) => {
                if let Some(e) = &t.value {
                    self.walk_expr(e, knot, stitch);
                }
                // Issue #2249: a `~ temp name: type` annotation, same TM-2
                // treatment as a struct field's or a `VAR`/`CONST`'s.
                if let Some(ann) = &t.annotation {
                    self.walk_type_annotation(ann, knot, stitch);
                }
                self.push_local(
                    t.name.text.clone(),
                    t.name.range,
                    SymbolKind::Temp,
                    knot,
                    stitch,
                    None,
                    t.annotation.clone(),
                    Lifetime::Frame,
                );
            }
            Stmt::Assignment(a) => {
                self.walk_expr(&a.target, knot, stitch);
                self.walk_expr(&a.value, knot, stitch);
            }
            Stmt::Return(r) => self.walk_return(r, knot, stitch),
            Stmt::ChoiceSet(cs) => self.walk_choice_set(cs, knot, stitch),
            Stmt::LabeledBlock(b) => self.walk_block(b, knot, stitch),
            Stmt::Conditional(c) => self.walk_conditional(c, knot, stitch),
            Stmt::Sequence(s) => self.walk_sequence(s, knot, stitch),
            Stmt::ExprStmt(e) | Stmt::AttachElement(e) => self.walk_expr(e, knot, stitch),
            Stmt::EndOfLine | Stmt::EndElementRun | Stmt::Include(_) => {}
            Stmt::LogicBlock(lb) => self.walk_logic_block(lb, knot, stitch),
            Stmt::Await(a) => {
                if let Some(e) = &a.condition {
                    self.walk_expr(e, knot, stitch);
                }
            }
        }
    }

    /// Shared by `Stmt::Return`/`BlockStmt::Return` (issue #2173 review
    /// finding on #2156): a tunnel redirect (`->-> target(args)`) stores its
    /// call args in `onwards_args`, not on the `DivertTarget` expression
    /// itself, so the generic `Expr::DivertTarget` arm in `walk_expr` (which
    /// always pushes `arg_count: None`) would silently lose them. When
    /// `r.value` is a bare `Expr::DivertTarget` under `ReturnKind::
    /// TunnelRedirect`, push the ref directly with
    /// `Some(r.onwards_args.len())` so `check_divert_arity` can check it;
    /// any other return-value shape (including a plain `-> target` stored
    /// value under `ReturnKind::Explicit`, which is never a redirect and
    /// never has onwards args) falls through to the ordinary `walk_expr`
    /// path with `arg_count: None`, unchanged.
    fn walk_return(&mut self, r: &Return, knot: Option<&str>, stitch: Option<&str>) {
        match (&r.value, r.kind) {
            (Some(Expr::DivertTarget(p)), ReturnKind::TunnelRedirect) => {
                let (path, module_qualified) = divert_path_text(p);
                self.push_ref(
                    path,
                    p.range,
                    RefKind::Divert,
                    knot,
                    stitch,
                    Some(r.onwards_args.len()),
                    module_qualified,
                );
            }
            (Some(e), _) => self.walk_expr(e, knot, stitch),
            (None, _) => {}
        }
        for e in &r.onwards_args {
            self.walk_expr(e, knot, stitch);
        }
    }

    fn walk_divert_target(
        &mut self,
        target: &DivertTarget,
        knot: Option<&str>,
        stitch: Option<&str>,
    ) {
        if let DivertPath::Path(p) = &target.path {
            // Issue #2156: carry the divert's own call-arg count through so
            // `brink-analyzer::resolve::resolve_divert` can arity-check it
            // (`E176`) exactly like `RefKind::Function` already does for an
            // ordinary call — this used to be hardcoded `None` regardless
            // of `target.args.len()`, which is why the check could never
            // fire for a divert on either dialect (see `E176`'s own doc
            // comment in `hir::diagnostics` for the full history).
            let (path, module_qualified) = divert_path_text(p);
            self.push_ref(
                path,
                p.range,
                RefKind::Divert,
                knot,
                stitch,
                Some(target.args.len()),
                module_qualified,
            );
        }
        for e in &target.args {
            self.walk_expr(e, knot, stitch);
        }
    }

    fn walk_content(&mut self, content: &Content, knot: Option<&str>, stitch: Option<&str>) {
        for part in &content.parts {
            self.walk_content_part(part, knot, stitch);
        }
        for tag in &content.tags {
            self.walk_tag(tag, knot, stitch);
        }
    }

    fn walk_content_part(&mut self, part: &ContentPart, knot: Option<&str>, stitch: Option<&str>) {
        match part {
            ContentPart::Interpolation(e) => self.walk_expr(e, knot, stitch),
            ContentPart::InlineConditional(c) => self.walk_conditional(c, knot, stitch),
            ContentPart::InlineSequence(s) => self.walk_sequence(s, knot, stitch),
            // A span is presentational (§4.3) — its children still carry
            // real references (an interpolation may sit inside `<b>…</b>`),
            // so the symbol index must see into it, same reasoning as
            // `hir::visit::walk_content_part`.
            ContentPart::Span(span) => {
                for child in &span.children {
                    self.walk_content_part(child, knot, stitch);
                }
            }
            ContentPart::Text(_) | ContentPart::Glue | ContentPart::Spring => {}
        }
    }

    /// Tag contents are one of `hir::visit`'s documented walker gaps — tag
    /// interpolations register real refs during lowering, same carve-out
    /// `brink_analyzer::admission` documents.
    fn walk_tag(&mut self, tag: &Tag, knot: Option<&str>, stitch: Option<&str>) {
        for part in &tag.parts {
            self.walk_content_part(part, knot, stitch);
        }
    }

    fn walk_choice_set(&mut self, cs: &ChoiceSet, knot: Option<&str>, stitch: Option<&str>) {
        for choice in &cs.choices {
            self.walk_choice(choice, knot, stitch);
        }
        self.walk_block(&cs.continuation, knot, stitch);
    }

    fn walk_choice(&mut self, choice: &Choice, knot: Option<&str>, stitch: Option<&str>) {
        if let Some(name) = &choice.label {
            let qualified = Self::qualify_label(knot, stitch, &name.text);
            self.push_label(qualified, name.range);
        }
        if let Some(e) = &choice.condition {
            self.walk_expr(e, knot, stitch);
        }
        // Guard-`as` binding (issue #1508) — same treatment as
        // `walk_conditional`'s `branch.binding`/`walk_if_stmt`'s
        // `i.binding`: index it as an ordinary local, so a `{n}` read in the
        // choice's text or body resolves instead of raising E025.
        self.open_block();
        self.push_as_binding(choice.binding.as_ref(), knot, stitch);
        if let Some(c) = &choice.start_content {
            self.walk_content(c, knot, stitch);
        }
        if let Some(c) = &choice.bracket_content {
            self.walk_content(c, knot, stitch);
        }
        if let Some(c) = &choice.inner_content {
            self.walk_content(c, knot, stitch);
        }
        for tag in &choice.tags {
            self.walk_tag(tag, knot, stitch);
        }
        self.walk_block(&choice.body, knot, stitch);
        self.close_block();
    }

    fn walk_conditional(&mut self, cond: &Conditional, knot: Option<&str>, stitch: Option<&str>) {
        if let CondKind::Switch(e) = &cond.kind {
            self.walk_expr(e, knot, stitch);
        }
        for branch in &cond.branches {
            if let Some(e) = &branch.condition {
                self.walk_expr(e, knot, stitch);
            }
            self.open_block();
            self.push_as_binding(branch.binding.as_ref(), knot, stitch);
            self.walk_block(&branch.body, knot, stitch);
            self.close_block();
        }
    }

    /// Index an `as` binding (B1b, issue #1475) as an ordinary local, so
    /// reads of the bound name inside the success arm resolve — and so
    /// hover/go-to-def/rename see it exactly as they see a `for`-loop
    /// variable or a block `let` (`walk_for_stmt`'s precedent).
    fn push_as_binding(
        &mut self,
        binding: Option<&crate::Name>,
        knot: Option<&str>,
        stitch: Option<&str>,
    ) {
        if let Some(name) = binding {
            self.push_local(
                name.text.clone(),
                name.range,
                SymbolKind::Temp,
                knot,
                stitch,
                None,
                None,
                Lifetime::Block,
            );
        }
    }

    fn walk_sequence(&mut self, seq: &Sequence, knot: Option<&str>, stitch: Option<&str>) {
        for branch in &seq.branches {
            self.walk_block(&branch.body, knot, stitch);
        }
    }

    fn walk_logic_block(&mut self, lb: &LogicBlock, knot: Option<&str>, stitch: Option<&str>) {
        if lb.scope != LogicBlockScope::Continues {
            self.open_block();
        }
        for bs in &lb.stmts {
            self.walk_block_stmt(bs, knot, stitch);
        }
        if lb.scope == LogicBlockScope::Standalone {
            self.close_block();
        }
    }

    fn walk_block_stmt(&mut self, bs: &BlockStmt, knot: Option<&str>, stitch: Option<&str>) {
        match bs {
            BlockStmt::TempDecl(t) => {
                if let Some(e) = &t.value {
                    self.walk_expr(e, knot, stitch);
                }
                // Issue #2249: block-scoped `temp`'s TM-2 annotation — same
                // treatment as `Stmt::TempDecl`'s (T1b's block-scoped
                // twin).
                if let Some(ann) = &t.annotation {
                    self.walk_type_annotation(ann, knot, stitch);
                }
                self.push_local(
                    t.name.text.clone(),
                    t.name.range,
                    SymbolKind::Temp,
                    knot,
                    stitch,
                    None,
                    t.annotation.clone(),
                    Lifetime::Block,
                );
            }
            BlockStmt::Assignment(a) => {
                self.walk_expr(&a.target, knot, stitch);
                self.walk_expr(&a.value, knot, stitch);
            }
            BlockStmt::Return(r) => self.walk_return(r, knot, stitch),
            BlockStmt::If(i) => self.walk_if_stmt(i, knot, stitch),
            BlockStmt::While(w) => self.walk_while_stmt(w, knot, stitch),
            BlockStmt::For(f) => self.walk_for_stmt(f, knot, stitch),
            BlockStmt::Break(_) | BlockStmt::Continue(_) => {}
            BlockStmt::ExprStmt(e) => self.walk_expr(e, knot, stitch),
            BlockStmt::Await(a) => {
                if let Some(e) = &a.condition {
                    self.walk_expr(e, knot, stitch);
                }
            }
        }
    }

    fn walk_if_stmt(&mut self, i: &IfStmt, knot: Option<&str>, stitch: Option<&str>) {
        self.walk_expr(&i.condition, knot, stitch);
        self.open_block();
        self.push_as_binding(i.binding.as_ref(), knot, stitch);
        for s in &i.body {
            self.walk_block_stmt(s, knot, stitch);
        }
        self.close_block();
        match &i.else_branch {
            Some(ElseBranch::ElseIf(inner)) => self.walk_if_stmt(inner, knot, stitch),
            Some(ElseBranch::Else(stmts)) => {
                self.open_block();
                for s in stmts {
                    self.walk_block_stmt(s, knot, stitch);
                }
                self.close_block();
            }
            None => {}
        }
    }

    fn walk_while_stmt(&mut self, w: &WhileStmt, knot: Option<&str>, stitch: Option<&str>) {
        self.walk_expr(&w.condition, knot, stitch);
        self.open_block();
        self.push_as_binding(w.binding.as_ref(), knot, stitch);
        for s in &w.body {
            self.walk_block_stmt(s, knot, stitch);
        }
        self.close_block();
    }

    fn walk_for_stmt(&mut self, f: &ForStmt, knot: Option<&str>, stitch: Option<&str>) {
        self.walk_expr(&f.iterable, knot, stitch);
        self.open_block();
        self.push_local(
            f.var_name.text.clone(),
            f.var_name.range,
            SymbolKind::Temp,
            knot,
            stitch,
            None,
            None,
            Lifetime::Block,
        );
        // Two-binding map iteration (`for k, v in m`, B2 issue #1461): the
        // second binding is a local too, for hover/goto-def/rename parity
        // with the first.
        if let Some(val_name) = &f.val_name {
            self.push_local(
                val_name.text.clone(),
                val_name.range,
                SymbolKind::Temp,
                knot,
                stitch,
                None,
                None,
                Lifetime::Block,
            );
        }
        for s in &f.body {
            self.walk_block_stmt(s, knot, stitch);
        }
        self.close_block();
    }

    // ─── Expressions ────────────────────────────────────────────────

    fn walk_expr(&mut self, expr: &Expr, knot: Option<&str>, stitch: Option<&str>) {
        match expr {
            Expr::Int(_) | Expr::Float(_) | Expr::Bool(_) | Expr::Null => {}
            Expr::String(s) => {
                for part in &s.parts {
                    if let StringPart::Interpolation(e) = part {
                        self.walk_expr(e, knot, stitch);
                    }
                }
            }
            Expr::Path(p) => {
                self.push_path_ref(p, RefKind::Variable, knot, stitch, None);
            }
            Expr::DivertTarget(p) => {
                let (path, module_qualified) = divert_path_text(p);
                self.push_ref(
                    path,
                    p.range,
                    RefKind::Divert,
                    knot,
                    stitch,
                    None,
                    module_qualified,
                );
            }
            Expr::ListLiteral(items) => {
                for p in items {
                    self.push_path_ref(p, RefKind::List, knot, stitch, None);
                }
            }
            Expr::Prefix(_, inner) | Expr::Postfix(inner, _) => {
                self.walk_expr(inner, knot, stitch);
            }
            Expr::Infix(ie) => {
                self.walk_expr(&ie.lhs, knot, stitch);
                self.walk_expr(&ie.rhs, knot, stitch);
            }
            Expr::Call(path, args) => {
                // `path.range` here — the callee `Path`'s own *whole* span —
                // is the origin of the call-path `ResolvedRef::range`
                // contract four downstream consumers key lookups on
                // unchanged; see that field's doc (issue #1561). Never
                // narrow this to a sub-segment.
                self.push_path_ref(path, RefKind::Function, knot, stitch, Some(args.len()));
                for a in args {
                    self.walk_expr(a, knot, stitch);
                }
            }
            Expr::ArrayLiteral(a) => {
                for e in &a.elements {
                    self.walk_expr(e, knot, stitch);
                }
            }
            Expr::MapLiteral(m) => {
                for (k, v) in &m.entries {
                    self.walk_expr(k, knot, stitch);
                    self.walk_expr(v, knot, stitch);
                }
            }
            Expr::Index(idx) => {
                self.walk_expr(&idx.base, knot, stitch);
                self.walk_expr(&idx.index, knot, stitch);
            }
            Expr::Range(r) => {
                self.walk_expr(&r.start, knot, stitch);
                self.walk_expr(&r.end, knot, stitch);
            }
            Expr::StructLiteral(sl) => {
                self.push_ref(
                    sl.shape.text.clone(),
                    sl.shape.range,
                    RefKind::Struct,
                    knot,
                    stitch,
                    None,
                    false,
                );
                for (_, v) in &sl.fields {
                    self.walk_expr(v, knot, stitch);
                }
            }
            Expr::FieldAccess(fa) => self.walk_expr(&fa.base, knot, stitch),
            Expr::FnLiteral(fl) => {
                // `arg_count` stays `None` here (never `Some(fl.args.len())`)
                // — `#fn` binds a *prefix* of the param row, unlike a direct
                // call, so full-arity checking doesn't apply (see
                // `brink_frontend_ink::expr::sigils`'s `FnLiteral` lowering doc).
                self.push_path_ref(&fl.target, RefKind::Function, knot, stitch, None);
                for a in &fl.args {
                    self.walk_expr(a, knot, stitch);
                }
            }
            Expr::RefArg(ra) => self.walk_expr(&ra.operand, knot, stitch),
            // A lambda (issue #1685) introduces locals — its params — and
            // then a body that reads them. The params are recorded with the
            // same `SymbolKind::Temp` a `for` binding and a `let` get: they
            // are bindings a construct introduces inside a body, not
            // declaration-header params, and recording them is what lets a
            // reference to `g` inside `|g| g.awake` resolve at all (as well
            // as giving hover/goto-def/rename the same handle they have on
            // every other local).
            Expr::Lambda(l) => self.walk_lambda(l, knot, stitch),
            // Block capture (issue #1839): the captured run is real body
            // content — a reference/call inside it needs the identical
            // symbol-table entries (hover/goto-def/rename) it would get at
            // its original top-level position, so it walks through
            // `walk_stmt` exactly as it did before capture.
            Expr::Fragment(stmts) => {
                for s in stmts {
                    self.walk_stmt(s, knot, stitch);
                }
            }
        }
    }

    /// A lambda (issue #1685) introduces locals — its params — and then a
    /// body that reads them. The params are recorded with the same
    /// `SymbolKind::Temp` a `for` binding and a `let` get: they are
    /// bindings a construct introduces inside a body, not
    /// declaration-header params, and recording them is what lets a
    /// reference to `g` inside `|g| g.awake` resolve at all (as well as
    /// giving hover/goto-def/rename the same handle they have on every
    /// other local).
    fn walk_lambda(&mut self, l: &LambdaExpr, knot: Option<&str>, stitch: Option<&str>) {
        self.open_block();
        for p in &l.params {
            self.push_local(
                p.name.text.clone(),
                p.name.range,
                SymbolKind::Temp,
                knot,
                stitch,
                None,
                None,
                Lifetime::Block,
            );
            // Issue #2272: a lambda param's own TM-2 annotation, same
            // registration gap as a knot/stitch param's (`project_knot`,
            // above) — a struct used only as a lambda param's type read as
            // unreferenced. `push_local` above deliberately still passes
            // `None` for the annotation slot itself (lambda params are
            // recorded as ordinary `SymbolKind::Temp` locals, which have no
            // `signature()`-firewall consumer of their own the way a
            // knot/stitch param's `LocalSymbol.annotation` does) — this
            // walk is only the reference registration, independent of that.
            if let Some(ann) = &p.annotation {
                self.walk_type_annotation(ann, knot, stitch);
            }
        }
        // Issue #2272: the lambda's own `: type` return annotation
        // (`LambdaExpr::return_type`) — same gap as its params just above.
        if let Some(rt) = &l.return_type {
            self.walk_type_annotation(rt, knot, stitch);
        }
        match &l.body {
            LambdaBody::Expr(e) => self.walk_expr(e, knot, stitch),
            LambdaBody::Block { stmts, tail } => {
                for s in stmts {
                    self.walk_block_stmt(s, knot, stitch);
                }
                if let Some(t) = tail {
                    self.walk_expr(t, knot, stitch);
                }
            }
        }
        self.close_block();
    }
}

// ─── Helpers ─────────────────────────────────────────────────────────

/// Whether an expression is a number, a bool or a text without a `{…}`.
fn is_plain_value(expr: &Expr) -> bool {
    match expr {
        Expr::Int(_) | Expr::Float(_) | Expr::Bool(_) => true,
        Expr::Prefix(PrefixOp::Negate, number) => is_plain_value(number),
        Expr::String(text) => {
            let mut parts = text.parts.iter();
            parts.all(|part| matches!(part, StringPart::Literal(_)))
        }
        _ => false,
    }
}

fn param_info(p: &Param) -> ParamInfo {
    ParamInfo {
        name: p.name.text.clone(),
        is_ref: p.is_ref,
        is_divert: p.is_divert,
    }
}

fn param_infos(params: &[Param]) -> Vec<ParamInfo> {
    params.iter().map(param_info).collect()
}

/// Dot-joined path text (`brink_frontend_ink::helpers::path_full_name`'s
/// twin — duplicated rather than reached-into, since that helper is
/// `pub(crate)` to `brink_frontend_ink` and this module has no other reason to
/// depend on the lowering module tree).
fn path_text(path: &Path) -> String {
    path.segments
        .iter()
        .map(|s| s.text.as_str())
        .collect::<Vec<_>>()
        .join(".")
}

/// The divert-target twin of [`path_text`] (issue #2287): a divert path
/// that crossed a module wall (`-> barter::haggle`, `Path::
/// crosses_module_wall`) is joined with `::` instead of `.`, so the
/// qualifier prefix and the bare target name split back apart cleanly in
/// `brink_analyzer::resolve::lookup_qualified_divert` — joining it with `.`
/// like every other path would make it indistinguishable from ink's own
/// dotted `knot.stitch` addressing, which is exactly the defect issue #2287
/// reported (`unresolved divert target: barter.haggle`, note the dot).
/// Returns the joined text and whether the wall was crossed, both destined
/// for `UnresolvedRef::path`/`UnresolvedRef::module_qualified`.
fn divert_path_text(path: &Path) -> (String, bool) {
    if path.crosses_module_wall {
        let text = path
            .segments
            .iter()
            .map(|s| s.text.as_str())
            .collect::<Vec<_>>()
            .join("::");
        (text, true)
    } else {
        (path_text(path), false)
    }
}

// ─── Tests ──────────────────────────────────────────────────────────
//
// These are the projection's *own* unit tests — the ones B0.3's admission
// check #1 (manifest⇄HIR agreement) retires into, per
// `docs/b0-sequencing.md` §B0.4: "you cannot disagree with yourself once
// the manifest IS a projection of HIR". Direct, fixture-driven assertions
// on `project_manifest`'s output for the shapes that matter — declared
// symbols with every metadata channel (doc/visibility/was/params), locals
// with their scope, every `RefKind`, and label qualification. The
// differential burn-in test
// (`crates/internal/brink-test-harness/tests/integration/b04_manifest_burn_in.rs`) is
// the corpus-wide proof this matches production; these are the readable,
// single-purpose regression tests for each shape.
