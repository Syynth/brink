//! Cross-file semantic analysis for inkle's ink narrative scripting language.
//!
//! The analyzer merges per-file `SymbolManifest`s from `brink-ir` into a
//! unified `SymbolIndex`, then runs validation passes (name resolution,
//! duplicate detection, type checking). Both `brink-compiler` and `brink-lsp`
//! consume the analysis result.

mod admission;
mod annotations;
mod anonymous_stateful;
mod await_purity;
mod body_scope;
mod checks;
mod coalesce;
mod comparator_contract;
mod compat_deny;
mod contains_domain;
mod conventions_confinement;
mod conversions;
mod determinism;
mod dialect_gate;
mod divert_value;
mod duplicates;
mod effects_assertions;
mod external_check;
mod fn_values;
mod harvest;
mod hidden_locals;
mod infer;
mod manifest;
mod map_keys;
mod markup_check;
mod modules;
mod name_clashes;
mod native_admission;
mod native_choice_dead_end;
mod no_world_reads;
mod option_conditions;
mod option_rules;
mod protocols;
mod range_refinement;
mod ref_projection;
mod resolve;
mod signature;
mod strict;
mod structs;
mod temp_dominance;
mod type_resolution;
mod ufcs;
mod validate;

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

pub use admission::validate_admission;
pub use annotations::{
    check as check_annotations, mismatches as annotation_mismatches, resolve as resolve_annotation,
};
pub use anonymous_stateful::check as check_anonymous_stateful;
pub use await_purity::{
    check as await_purity_diagnostics, condition_callees as await_condition_callees, hir_has_await,
};
pub use brink_ir::FileId;
pub use brink_ir::ResolutionMap;
pub use checks::{Checks, HostChecks, StrictTypes, Words};
pub use coalesce::{
    CoalesceChain, CoalesceShape, CoalesceStep, CoalesceTable, project_has_coalesce,
    to_lir_lookup as coalesce_lir_lookup,
};
pub use comparator_contract::{
    check as comparator_contract_diagnostics, comparator_callees, hir_has_comparator_site,
};
pub use conventions_confinement::{
    conventions_module_diagnostics, conventions_pointer_unresolvable_diagnostics,
    conventions_unconfigured_diagnostics,
};
pub use effects_assertions::{
    assertion_defs as effects_assertion_defs, check as effects_assertion_diagnostics,
    effect_atom_name,
};
pub use external_check::{
    ExternalCheckSeverity, InferredType, ResolvedParam, ResolvedType,
    SemanticTypeDiagnosticSeverity, SymbolMeta, ValueMeta,
};
pub use harvest::{
    CueHarvest, HarvestIndex, HarvestNames, HarvestSite, SpanHarvest, SpanNames, harvest,
};
pub use infer::{
    BodyTypes, CallGraph, CoalesceError, DeclaredTy, Def, DirectCallArgMismatch, EffectAtoms,
    EffectRow, FieldAssignMismatch, FnRow, IndexMismatch, InferenceResult, InferredSig,
    LambdaAnnotationMismatch, LambdaEscapeSlot, OperatorMismatch, OperatorProblem,
    ResolutionsByFile, SccGraph, TempSlot, Ty, TypedAssignMismatch, UfcsCallArgs, ValueCallFact,
    ValueCallKind, assignable, call_edges, coalesce, collect_external_sigs,
    declared_lambdas_def_id, def_body, def_effect_atoms, effects_project, erase_fn_rows,
    has_declared_lambdas, infer_project, inferable_defs, inferable_defs_from_index, ref_assignable,
    referenced_globals, root_content_def_id, scc_graph, solve_scc, solve_scc_effects, unify,
    unify_all,
};
pub use manifest::{ModuleMap, ResolvedModule, Stories, local_definition_id};
pub use native_admission::validate_native_accept_list;
pub use native_choice_dead_end::check as check_native_choice_dead_end;
pub use no_world_reads::check as no_world_reads_diagnostics;
pub use protocols::{
    Protocol, ProtocolImplDecl, check_protocol_impls, check_reserved_names,
    is_reserved_protocol_name, iterate_element_ty, iterate_val_ty,
};
pub use resolve::{ImportScope, import_scopes};
pub use signature::{FileLookup, Sig, local_signature, signature, signature_in};
pub use structs::{ShapeInfo, ShapeTable, declared_shapes};
pub use ufcs::{
    NodeKey, SideTable, UfcsArgMismatch, UfcsTable, UfcsVerdict, project_has_ufcs_call,
    resolve as resolve_ufcs_calls, to_lir_lookup as ufcs_lir_lookup,
};

/// Issue #2856: test-only re-export of the resolver's compiler-reserved
/// name predicates, so `tests/integration/proptest_resolve.rs`'s `completeness`
/// property can filter by the REAL production name sets rather than a
/// hand-duplicated copy that would silently drift the moment a name is
/// added to either list. As of issue #2863, `resolve::is_builtin_function`/
/// `is_t1b_stdlib_name` are themselves thin delegates to the single
/// canonical list in `brink_ir::lir` — a third hand-copy in a test file was
/// rejected for the same reason that delegation replaced the old
/// hand-synced pair. `#[doc(hidden)]`: not part of this crate's real
/// public API, only reachable because `mod resolve` is private and
/// re-exporting is the one way to hand a `pub(crate)`-adjacent item to an
/// external test crate without also exposing the whole `resolve` module.
#[doc(hidden)]
pub mod test_support {
    pub use crate::resolve::{is_builtin_function, is_t1b_stdlib_name};

    use crate::{Checks, StrictTypes, Words};

    // The rows of `brink-db`'s `checks_for`, for tests that sit below it. A
    // test there keeps them the same.

    /// `.ink` with `dialect = "strict-ink"`.
    pub const STRICT_INK: Checks = Checks {
        reject_extensions: true,
        annotations: false,
        literals: false,
        function_values: false,
        bare_function_names: false,
        reserved_names: false,
        effects: false,
        names_per_module: false,
        one_kind_per_name: true,
        words: Words::INK,
        strict_types: StrictTypes::Off,
    };
    /// `.ink` with `dialect = "brink"`.
    pub const EXTENDED_INK: Checks = Checks {
        reject_extensions: false,
        annotations: true,
        literals: true,
        function_values: true,
        bare_function_names: false,
        reserved_names: true,
        effects: true,
        names_per_module: true,
        one_kind_per_name: false,
        words: Words::INK,
        strict_types: StrictTypes::On,
    };
    /// `.ink` with `dialect = "brink"` and `types = "gradual"`.
    pub const GRADUAL_EXTENDED_INK: Checks = Checks {
        strict_types: StrictTypes::Off,
        ..EXTENDED_INK
    };
    /// `.brink`.
    pub const NATIVE: Checks = Checks {
        reject_extensions: false,
        annotations: true,
        literals: true,
        function_values: false,
        bare_function_names: true,
        reserved_names: true,
        effects: true,
        names_per_module: true,
        one_kind_per_name: false,
        words: Words::NATIVE,
        strict_types: StrictTypes::On,
    };
}

use brink_format::DefinitionId;
use brink_ir::{
    Diagnostic, DocBlock, HirFile, HostManifest, ManifestExternal, SemanticTypeDef, SymbolIndex,
    SymbolKind, SymbolManifest,
};

/// The output of cross-file semantic analysis.
///
/// `PartialEq` supports early-cutoff backdating when the result is produced
/// by the salsa `analysis` query in `brink-db`.
#[derive(Debug, Clone, PartialEq)]
pub struct AnalysisResult {
    /// The unified symbol index.
    pub index: Arc<SymbolIndex>,
    /// Resolved references: maps source range → definition id.
    pub resolutions: ResolutionMap,
    /// Diagnostics produced during analysis (duplicate definitions, unresolved refs, etc.).
    pub diagnostics: Vec<Diagnostic>,
    /// Per-symbol metadata enrichment (docs, resolved types, initializer
    /// values), keyed by `DefinitionId`. Empty when no host manifest is
    /// registered and no inline `///` docs are present.
    pub symbol_meta: BTreeMap<DefinitionId, SymbolMeta>,
}

/// Build the project-wide declaration index from per-file symbol manifests.
///
/// Query-shaped seam for the scripting substrate (spec §4, layer 2 —
/// `symbol_index()`): a pure function of the per-file manifests, returning
/// the merged index plus indexing diagnostics (duplicate definitions,
/// built-in shadowing). Declarations only — no body analysis happens here,
/// though the index does include body-declared locals (params/temps), which
/// hierarchical resolution needs.
#[must_use]
pub fn symbol_index(files: &[(FileId, &SymbolManifest)]) -> (Arc<SymbolIndex>, Vec<Diagnostic>) {
    let (index, diagnostics) = manifest::merge_manifests(files);
    (Arc::new(index), diagnostics)
}

/// The merged symbol index with `DefinitionId`s qualified by each file's
/// **declared** module (M-1, docs/modules-spec.md §5).
///
/// Identical to [`symbol_index`] for undeclared stem-modules (the entire
/// pre-modules corpus) — byte-identical `DefinitionId`s — and qualifies
/// names by module only for files carrying `#@module`. `brink-db`'s
/// `symbol_index_query` builds the [`ModuleMap`] from file stems,
/// `#@module` declarations, and the INCLUDE graph, then calls this.
///
/// Two files may declare the same name in different modules when
/// [`Checks::names_per_module`] is on for both.
#[must_use]
pub fn symbol_index_with_modules(
    files: &[(FileId, &SymbolManifest, Checks)],
    modules: &ModuleMap,
    stories: &Stories,
) -> (Arc<SymbolIndex>, Vec<Diagnostic>) {
    let (index, diagnostics) = manifest::merge_manifests_with_modules(files, modules, stories);
    (Arc::new(index), diagnostics)
}

/// Resolve one file's references against the project-wide symbol index.
///
/// Query-shaped seam for the scripting substrate (spec §4, layer 2 —
/// `resolve(FileId)`): a pure function of the symbol index and this file's
/// own manifest. It never reads another file's content, so a body edit in
/// file B can only affect file A's resolutions by way of the shared index.
#[must_use]
pub fn resolve(
    file: FileId,
    manifest: &SymbolManifest,
    index: &SymbolIndex,
    scope: &ImportScope,
) -> (Arc<ResolutionMap>, Vec<Diagnostic>) {
    resolve_with_root_temps(file, manifest, index, scope, &BTreeSet::new())
}

/// [`resolve`] for a file that shares its root content's frame with others:
/// `root_temps` are the names those declare there with `~ temp` (#3838).
#[must_use]
pub fn resolve_with_root_temps(
    file: FileId,
    manifest: &SymbolManifest,
    index: &SymbolIndex,
    scope: &ImportScope,
    root_temps: &BTreeSet<String>,
) -> (Arc<ResolutionMap>, Vec<Diagnostic>) {
    let (map, diagnostics) = resolve::resolve_file(index, scope, file, manifest, root_temps);
    (Arc::new(map), diagnostics)
}

/// Run cross-file semantic analysis with default options (no host manifest).
///
/// **Test-fixture surface** (option A total, ruled 2026-08-24): production
/// analysis is `brink-db`'s salsa composition (`analysis_query` /
/// `subset_analysis_query`) — every IDE/LSP/editor/compile path routes
/// there. This wrapper exists for unit tests that lower a fixture by hand
/// and want the analyzer's own composition over it, module-blind and on
/// `.ink` rules; it deliberately has NO `ModuleMap` or `Checks` parameter
/// — the two degrees of freedom the retired `analyze_with_modules`
/// monolith let callers hold wrong (the #1347/#1526/#1553/#1358
/// divergence class) no longer exist to be misheld.
pub fn analyze(files: &[(FileId, &HirFile, &SymbolManifest)]) -> AnalysisResult {
    analyze_with(files, test_support::STRICT_INK, HostChecks::default())
}

/// [`analyze`] with a choice of checks, the same for every file, and with host
/// settings. It is for tests too, and has no module parameter either.
///
/// **Module-blind** (issue #1526): with no [`ModuleMap`] there is nothing to
/// qualify identity by, so every symbol hashes by bare name (`module: None`)
/// and the import scope reads each file's own declared `#@module` only.
/// `DefinitionId`s minted here for declared-module files do not match
/// `brink-db`'s — never use them as keys into db per-def queries.
pub fn analyze_with(
    files: &[(FileId, &HirFile, &SymbolManifest)],
    checks: Checks,
    host: HostChecks<'_>,
) -> AnalysisResult {
    let modules = ModuleMap::new();
    let manifest_inputs: Vec<(FileId, &SymbolManifest, Checks)> = files
        .iter()
        .map(|&(id, _hir, manifest)| (id, manifest, checks))
        .collect();
    let (index, mut diagnostics) =
        symbol_index_with_modules(&manifest_inputs, &modules, &Stories::default());
    let mut resolutions = ResolutionMap::new();
    let mut scopes: BTreeMap<FileId, ImportScope> = BTreeMap::new();
    for &(file_id, hir, manifest) in files {
        let scope = ImportScope::new(hir.module.as_ref().map(|m| m.name.clone()), &hir.imports);
        let (file_map, file_diags) = resolve(file_id, manifest, &index, &scope);
        resolutions.extend(Arc::unwrap_or_clone(file_map));
        diagnostics.extend(file_diags);
        scopes.insert(file_id, scope);
    }
    let files: Vec<_> = files
        .iter()
        .map(|&(id, hir, manifest)| (id, hir, manifest, checks))
        .collect();
    finish_analysis(&files, index, resolutions, diagnostics, host, None, &scopes)
}

/// Per-file diagnostic contributors (issue #632 / FG-3,
/// `docs/fine-grained-salsa-proposal.md` §1 item 4): structural validation,
/// the dialect gate, and (brink dialect only) annotation-*content* checks —
/// the three passes `finish_analysis` used to run as whole-project loops
/// (`validate::validate`/`dialect_gate::check`/`annotations::check`, each
/// internally iterating every file) even though none of them actually reads
/// another file's state:
///
/// - [`validate::validate`] never reads cross-file state at all.
/// - [`dialect_gate::check`]'s only cross-file-shaped input, the resolution
///   map, is queried only for `(this file, range)` pairs — a reference's
///   resolution record always carries the file the reference itself lives
///   in, never another file's — so `file_resolutions` need only be this
///   file's own slice.
/// - [`annotations::check`]'s cross-file inputs are the project's declared
///   `LIST`/`STRUCT` names (derivable from a range-free index projection)
///   and, for `Handle<K>` (T1d-2, docs/t1d-spec.md §3), the registered host
///   manifest — project-wide, host-set config, not file-edit-derived, so
///   reading it here is the same coarse dependency shape `dialect` already
///   is, not a reintroduction of whole-project churn.
///
/// This is the query-shaped seam `brink-db`'s `per_file_diagnostics_query`
/// wraps: a body edit in file Y leaves file X's per-file contributor memo
/// untouched (pinned by `fg3_dependency_edges.rs`).
///
/// `checks` says which of the optional ones this file gets.
///
/// `scope` (issue #2272): this file's own **declared-module** [`ImportScope`]
/// — the exact scope [`resolve`] already resolves this file's references
/// against (every caller here builds it the identical way: `analyze_with_modules`'s
/// per-file loop / `brink-db`'s `resolve_query`, never re-derived from
/// `hir.module` in isolation — that field carries a deliberately empty name
/// for a native file, see `analyze_with_modules`'s own comment). Threaded
/// through to [`annotations::check`], whose referrer-scoped struct-name
/// lookup must agree with [`crate::resolve::resolve_type_ref`]'s own
/// `RefKind::Type` resolution on exactly the same scope, or the two silently
/// diverge (issue #2272's own root cause: a per-file-local re-derivation
/// disagreed with the real declared-module identity for a std/native file).
#[must_use]
#[expect(
    clippy::too_many_arguments,
    reason = "each is one input that `brink-db` tracks on its own"
)]
pub fn per_file_diagnostics(
    file: FileId,
    hir: &HirFile,
    manifest: &SymbolManifest,
    file_resolutions: &ResolutionMap,
    index: &SymbolIndex,
    checks: Checks,
    host_manifest: Option<&HostManifest>,
    scope: &ImportScope,
) -> Vec<Diagnostic> {
    let files = [(file, hir)];
    let mut out = validate::validate(&files);
    if checks.reject_extensions {
        // `E051` already rejects every block and lambda as a whole.
        out.extend(dialect_gate::check(&files, file_resolutions));
    } else {
        out.extend(hidden_locals::check(file, hir, manifest, file_resolutions));
    }
    // NS-A1 E107 (bare-`none`-needs-context, docs/stdlib-spec.md §1.4) —
    // dialect-INDEPENDENT, unlike the brink-only block below: the rule is
    // part of the Option package itself. Same per-file
    // argument as `dialect_gate`: the resolution records consulted always
    // carry this file's own id.
    out.extend(option_rules::check(&files, file_resolutions));
    // E193 (#3354, RULED 2026-09-01 option C): a classic `~ temp` read on a
    // path its declaration does not dominate. Dialect- and
    // surface-independent — the mistake is a property of the weave, and
    // both frontends produce the same block tree for it. Per-file by
    // construction: a temp lives in one knot's call frame, and a knot's
    // body lives in exactly one file.
    let locals = temp_dominance::LocalRefs::new(file, file_resolutions);
    out.extend(temp_dominance::check(file, hir, &locals, checks.words));
    out.extend(divert_value::check(
        file,
        hir,
        file_resolutions,
        index,
        &locals,
    ));
    // E194 (#3373, RULED 2026-09-01): the compat-deny tier's first member —
    // a knot's `~ temp` read from one of its stitches. Split out of
    // `E193`'s former shape 4; same dialect/surface independence and
    // per-file locality argument as above.
    out.extend(compat_deny::knot_temp_from_stitch::check(
        file,
        hir,
        &locals,
        checks.words,
    ));
    // Under strict ink an annotation is already rejected whole (E051), and
    // critiquing the inside of rejected syntax is noise (maintainer ruling
    // 2026-07-13). The literals below are the same.
    if checks.annotations {
        out.extend(annotations::check(file, hir, index, host_manifest, scope));
    }
    if checks.function_values {
        // `#fn` (T1c) and `ref lvalue-path` (T1e-1, docs/t1e-spec.md §2/§6).
        // Per-file by the same argument as `dialect_gate`: the resolution
        // records consulted always carry this file's own id.
        out.extend(fn_values::check(&files, file_resolutions, index));
        out.extend(ref_projection::check(&files, file_resolutions, index));
    }
    if checks.reserved_names {
        // NS-A3 protocol-registry names (F6 ruled 2026-07-19,
        // docs/stdlib-spec.md §9.6): declaring `display`/`compare`/`next` is
        // a hard error, not an E035 warning.
        out.extend(protocols::check_reserved_names(&files));
    }
    if checks.literals {
        // These run whether or not the file is strictly typed: each is a
        // mistake visible in the literal or declaration itself, with no shape
        // resolution or inference needed.
        out.extend(structs::check_duplicates(&files));
        out.extend(annotations::check_reserved_type_names(&files));
        out.extend(map_keys::check(&files));
        out.extend(map_keys::check_duplicate_keys(&files));
    }
    if checks.bare_function_names {
        out.extend(fn_values::check_bare_refs(&files, file_resolutions, index));
    }
    // Inline-markup vocabulary checks (E164/E165, issue #1733,
    // docs/prose-dialect-spec.md §4.2). No switch: the pass does nothing
    // unless the source has a span and the host manifest declares a markup
    // vocabulary. Freeform is the default (§4.2).
    out.extend(markup_check::check(&[(file, hir)], host_manifest));
    out
}

/// Collect inline `///` docs across all files, keyed by `(kind, declared
/// name)` — the project-wide doc merge feeding the external/callable/value
/// enrichment passes. Exposed as its own seam (issue #750 / FG-3
/// completion) so `brink-db` can memoize it behind an `Eq`-cutoff query:
/// [`DocBlock`] carries no ranges, so any edit that leaves every `///`
/// block's parsed content intact backdates the memo even though the pass
/// reads every file's manifest.
#[must_use]
pub fn project_inline_docs(
    files: &[(FileId, &SymbolManifest)],
) -> BTreeMap<(SymbolKind, String), DocBlock> {
    collect_inline_docs(files)
}

/// The index-driven half of the external-check family (issue #750 / FG-3
/// completion): host-manifest enrichment + checks for `EXTERNAL`s
/// ([`external_check::analyze_externals`] — arity `E039`, unknown semantic
/// types `E040`) followed by knot/stitch doc enrichment
/// ([`external_check::enrich_callables`], same `E040` vocabulary), in
/// exactly that order for both the diagnostics and the `symbol_meta`
/// merge. Reads the index and the merged inline docs only — never any
/// file's HIR — which is what lets `brink-db` memoize it separately from
/// the per-file HIR walks ([`file_value_meta`] /
/// [`file_call_site_diagnostics`]).
#[must_use]
pub fn external_meta_diagnostics(
    index: &SymbolIndex,
    inline_docs: &BTreeMap<(SymbolKind, String), DocBlock>,
    host: HostChecks<'_>,
) -> (BTreeMap<DefinitionId, SymbolMeta>, Vec<Diagnostic>) {
    let (types, registered) = manifest_maps(host.manifest);
    let has_manifest = host.manifest.is_some();
    // Unknown-semantic-type checking (`E040`) is on when a manifest is
    // registered, or when the severity lever is explicitly raised to `Error`
    // (#532) — a host can opt back into strict checking with no manifest.
    let check_unknown_types =
        has_manifest || host.semantic_type_check == SemanticTypeDiagnosticSeverity::Error;
    let (mut symbol_meta, mut diagnostics) = external_check::analyze_externals(
        index,
        inline_docs,
        &types,
        &registered,
        host.external_check,
        check_unknown_types,
    );

    // Knot/stitch doc enrichment (presentational; shares the semantic-type
    // vocabulary, so unknown types still diagnose — but only once a manifest
    // is registered, or the severity lever is raised (#339/#532); see
    // `resolve_type`).
    let (callable_meta, callable_diags) = external_check::enrich_callables(
        index,
        inline_docs,
        &types,
        host.external_check,
        check_unknown_types,
    );
    diagnostics.extend(callable_diags);
    symbol_meta.extend(callable_meta);

    (symbol_meta, diagnostics)
}

/// Project the external-kind entries of an enrichment map to a name-keyed
/// map for the call-site checks (issue #750 / FG-3 completion). Range-free
/// by construction ([`SymbolMeta`] carries no spans), so `brink-db` can put
/// an `Eq`-cutoff memo between the (often-invalidated, full-ranged-index-
/// reading) enrichment pass and every file's call-site walk — the
/// `resolution_index` playbook.
///
/// Fed [`external_meta_diagnostics`]'s output, this is identical to the
/// pre-split filter over the *fully merged* `symbol_meta`: the callable
/// ([`external_check::enrich_callables`]) and value
/// ([`external_check::infer_value_meta`]) passes only ever key
/// `Knot`/`Stitch` and `Variable`/`Constant`/`List` ids respectively, so no
/// entry they add can pass the `SymbolKind::External` filter here.
/// Same-name duplicates resolve identically too: iteration is in
/// `DefinitionId` order in both shapes, later entries overwriting.
#[must_use]
pub fn call_site_metas(
    index: &SymbolIndex,
    metas: &BTreeMap<DefinitionId, SymbolMeta>,
) -> BTreeMap<String, SymbolMeta> {
    metas
        .iter()
        .filter_map(|(id, meta)| {
            index.symbols.get(id).and_then(|s| {
                (s.kind == SymbolKind::External).then(|| (s.name.clone(), meta.clone()))
            })
        })
        .collect()
}

/// One file's VAR/CONST/LIST initializer/doc enrichment (issue #750 / FG-3
/// completion — the per-file slice of [`external_check::infer_value_meta`],
/// which `whole_project_diagnostics` used to run as one loop over every
/// file's HIR). Purely presentational — never produces diagnostics. A
/// declaration's initializer lives in exactly one file, so the per-file
/// split is behavior-neutral: the whole-project result is the file-order
/// merge of the per-file maps (later files overwrite on the — deliberately
/// deterministic — duplicate-name id collision, exactly as the single loop
/// did). Reads no symbol ranges from `index` (only `by_name` + `kind`), so
/// a range-zeroed index projection serves it.
#[must_use]
pub fn file_value_meta(
    file: FileId,
    hir: &HirFile,
    index: &SymbolIndex,
    inline_docs: &BTreeMap<(SymbolKind, String), DocBlock>,
) -> BTreeMap<DefinitionId, SymbolMeta> {
    external_check::infer_value_meta(&[(file, hir)], index, inline_docs)
}

/// One file's external call-site literal checks (`E041` type mismatch,
/// `E042` closed domain) — the per-file slice of
/// [`external_check::check_call_sites`] (issue #750 / FG-3 completion).
/// The checker only ever reads the file it is visiting plus the name-keyed
/// external metas, so the per-file split is behavior-neutral; the caller
/// owns both the [`ExternalCheckSeverity`] gate and the file-order
/// concatenation the single whole-project walk produced.
#[must_use]
pub fn file_call_site_diagnostics(
    file: FileId,
    hir: &HirFile,
    metas: &BTreeMap<String, SymbolMeta>,
) -> Vec<Diagnostic> {
    let name_to_meta: BTreeMap<&str, &SymbolMeta> = metas
        .iter()
        .map(|(name, meta)| (name.as_str(), meta))
        .collect();
    external_check::check_call_sites(&[(file, hir)], &name_to_meta)
}

/// The M-2 module import + visibility checks (docs/modules-spec.md
/// §2/§4/§7): import well-formedness and cross-module `#@private`
/// reference enforcement. Purely additive — every trigger needs an
/// `IMPORT`/`#@private`/`#@public` construct absent from the pre-modules
/// world, so the oracle/tier1 corpus is untouched. Genuinely whole-project
/// (reads every file's HIR plus the project-wide resolutions to walk
/// cross-module references), so it stays a whole-project pass in
/// `brink-db`'s decomposed `whole_project_diagnostics_query` rather than
/// gaining a per-file split here (issue #750 / FG-3 completion rebase note;
/// a per-file slice is possible FG-4-era work if module churn is ever hot).
#[must_use]
pub fn module_diagnostics(
    files: &[(FileId, &HirFile)],
    index: &SymbolIndex,
    resolutions: &ResolutionMap,
) -> Vec<Diagnostic> {
    modules::check(files, index, resolutions)
}

/// The strict typed-mode pass (docs/typed-mode-spec.md §1/§9-step-3),
/// extracted from `whole_project_diagnostics`'s body (issue #750 / FG-3
/// completion) so `brink-db` can run it without also paying for the
/// external-check family's inputs. Returns empty under `types = gradual` —
/// byte-identical, forever.
///
/// [`Checks::strict_types`] decides this per file. The passes read the whole
/// project, because a type can come from a declaration in another file, and
/// then only what they say about strictly typed files is reported. Inference
/// is run here unless the caller passes `strict_inference` — see
/// [`whole_project_diagnostics`]'s doc.
///
/// Asking for strict types where a file can't have them is one mistake in the
/// project's settings, so `E064` is reported once, on the first such file.
///
/// `inline_docs` (issue #805): forwarded to [`infer::infer_project`]'s own
/// `EXTERNAL`-signature seeding when `strict_inference` isn't already
/// supplied — the pure/self-contained fallback path only; `brink-db`'s
/// production seam always supplies `strict_inference` (its FG-narrowed
/// `type_inference_query`, which reads `inline_docs_query` itself through
/// `solve_scc_query`), so this parameter is inert there. Kept required
/// (rather than defaulted away) so the pure path stays composed-equals-
/// monolithic with the salsa one for every caller, not just the memoized
/// production one.
///
/// `give_way` is called between the passes, and may panic to stop them: on a
/// large project they take long together.
#[must_use]
pub fn strict_diagnostics(
    files: &[(FileId, &HirFile, &SymbolManifest, Checks)],
    index: &SymbolIndex,
    resolutions: &ResolutionMap,
    host: HostChecks<'_>,
    strict_inference: Option<&InferenceResult>,
    inline_docs: &BTreeMap<(SymbolKind, String), DocBlock>,
    give_way: &dyn Fn(),
) -> Vec<Diagnostic> {
    let mut diagnostics = Vec::new();
    if let Some(&(file, ..)) = files
        .iter()
        .find(|(.., checks)| checks.strict_types == StrictTypes::Unavailable)
    {
        diagnostics.push(strict::unavailable_error(file));
    }

    let strict_files: BTreeSet<FileId> = files
        .iter()
        .filter(|(.., checks)| checks.strict_types == StrictTypes::On)
        .map(|&(file, ..)| file)
        .collect();
    if strict_files.is_empty() {
        return diagnostics;
    }

    let hidden_locals = files
        .iter()
        .map(|&(file, _, manifest, _)| (file, hidden_locals::scopes(file, manifest, resolutions)))
        .collect();
    let files: Vec<(FileId, &HirFile)> = files.iter().map(|&(id, hir, ..)| (id, hir)).collect();
    let owned_inference;
    let inference = if let Some(inf) = strict_inference {
        inf
    } else {
        owned_inference =
            infer::infer_project(&files, index, resolutions, host.manifest, inline_docs);
        &owned_inference
    };
    let mut found = strict::check(
        &files,
        index,
        inference,
        resolutions,
        host.manifest,
        &hidden_locals,
        give_way,
    );
    // Issue #1004: escape-check each registered `EXTERNAL` declaration's own
    // param types against the manifest/inline-doc signatures. `strict::check`
    // above only walks `hir.knots`, so a manifest-typed external param would
    // otherwise never be verified — resolved types stay clean, an
    // unresolvable `ManifestParam.ty` reports `E065` at the external's own
    // declaration span. Seeded from the same `collect_external_sigs`
    // resolution that feeds call-site argument checking.
    let external_sigs = infer::collect_external_sigs(index, host.manifest, inline_docs);
    found.extend(strict::check_external_escapes(index, &external_sigs));

    diagnostics.extend(found.into_iter().filter(|d| strict_files.contains(&d.file)));
    diagnostics
}

/// Whole-project diagnostic contributors that genuinely need cross-file
/// state (issue #632 / FG-3 design doc §1), now composed of the same
/// per-pass seams `brink-db`'s decomposed queries wrap (issue #750 / FG-3
/// completion) — [`module_diagnostics`], [`strict_diagnostics`],
/// [`external_meta_diagnostics`], per-file [`file_value_meta`], and per-file
/// [`file_call_site_diagnostics`] behind [`call_site_metas`] — in exactly
/// the pre-split order, so the query-composed result is identical to this
/// monolithic one by construction (pinned by `query_equivalence.rs`).
///
/// `strict_inference`: TM-3's strict pass needs a whole-project
/// [`InferenceResult`] (docs/typed-mode-spec.md §9-step-3 — E063 auto-wiring
/// "must run inference anyway"). Pass `None` to have this function compute
/// its own via [`infer_project`] (the self-contained default —
/// [`analyze_with`]'s pure, non-salsa path). Pass `Some` to reuse an
/// already-computed result instead — `brink-db` supplies its FG-narrowed,
/// per-SCC-memoized `type_inference_query` here so strict mode's
/// warm-reanalyze cost is the incremental one the FG spine exists for, not a
/// from-scratch whole-project solve on every keystroke. Ignored entirely
/// when no file is strictly typed.
#[must_use]
pub fn whole_project_diagnostics(
    files: &[(FileId, &HirFile, &SymbolManifest, Checks)],
    index: &SymbolIndex,
    resolutions: &ResolutionMap,
    host: HostChecks<'_>,
    strict_inference: Option<&InferenceResult>,
) -> (Vec<Diagnostic>, BTreeMap<DefinitionId, SymbolMeta>) {
    let manifest_inputs: Vec<(FileId, &SymbolManifest)> = files
        .iter()
        .map(|&(id, _hir, manifest, _)| (id, manifest))
        .collect();
    let hir_inputs: Vec<(FileId, &HirFile)> =
        files.iter().map(|&(id, hir, ..)| (id, hir)).collect();

    // Computed once, up front (moved ahead of `strict_diagnostics`, issue
    // #805): both the TM-3 strict pass's `EXTERNAL`-signature seeding and
    // the host-manifest enrichment pass below need the project-wide merged
    // `///` doc map.
    let inline_docs = collect_inline_docs(&manifest_inputs);

    // M-2 module import + visibility checks (docs/modules-spec.md
    // §2/§4/§7), first in diagnostic order.
    let mut diagnostics = module_diagnostics(&hir_inputs, index, resolutions);

    // TM-3 strict typed-mode policy. Gradual mode returns empty here —
    // byte-identical, forever.
    diagnostics.extend(strict_diagnostics(
        files,
        index,
        resolutions,
        host,
        strict_inference,
        &inline_docs,
        &|| (),
    ));

    // Host-manifest enrichment + checks (tooling/author-time only) — the
    // index-driven half: externals (E039/E040), then callables.
    let (mut symbol_meta, ext_diags) = external_meta_diagnostics(index, &inline_docs, host);
    diagnostics.extend(ext_diags);

    // Name-keyed external metas for the call-site checks — built before the
    // value-meta merge, which is identical to the pre-split post-merge
    // filter (see `call_site_metas`'s doc for the argument).
    let cs_metas = call_site_metas(index, &symbol_meta);

    // VAR/CONST initializer info + LIST docs (presentational, no
    // diagnostics), merged in file order.
    for &(file_id, hir, ..) in files {
        symbol_meta.extend(file_value_meta(file_id, hir, index, &inline_docs));
    }

    // Call-site literal checks (type mismatch, closed domain) over the HIR,
    // in file order. Externals only — knot/stitch metadata is
    // presentational, not binding.
    if host.external_check != ExternalCheckSeverity::Off {
        for &(file_id, hir, ..) in files {
            diagnostics.extend(file_call_site_diagnostics(file_id, hir, &cs_metas));
        }
    }

    // B3a UFCS resolution (issue #1482, D1–D5 RULED 2026-07-26). Its
    // diagnostics come last. The comparator-contract gate below asks the
    // table what a method call calls, and LIR lowering and the IDE get the
    // same table through [`ufcs_resolution`].
    //
    // Dialect-independent, for the reason `ufcs`' module doc gives: a
    // multi-segment `Expr::Call` path can only originate in the native
    // frontend, so the gate is structural rather than policy-driven — the
    // ink corpus never reaches this pass. Lazy on the same argument as
    // `needs_effects` above: a project with no dotted-callee call anywhere
    // pays nothing.
    let (ufcs_table, ufcs_diagnostics) = if hir_inputs
        .iter()
        .any(|&(_, hir)| ufcs::project_has_ufcs_call(hir))
    {
        let owned_inference;
        let inference = if let Some(inf) = strict_inference {
            inf
        } else {
            owned_inference =
                infer::infer_project(&hir_inputs, index, resolutions, host.manifest, &inline_docs);
            &owned_inference
        };
        ufcs::resolve(&hir_inputs, index, resolutions, inference)
    } else {
        (UfcsTable::new(), Vec::new())
    };

    // T2-2 `#@effects(…)` exceedance check (docs/effects-spec.md §10, issue
    // #861). Only pays for `effects_project`'s whole-project inference when at least one
    // assertion actually exists anywhere in the project — an unannotated
    // project stays effects-inference-free, matching T2-1's advisory-only
    // posture.
    //
    // The FS-2 `await`-condition purity gate (E105,
    // docs/flow-suspension-spec.md §3/§5, issue #928) rides the same
    // whole-project effect table and the same laziness:
    // it needs `effects_project`'s rows to judge a condition's transitive
    // effect, so both passes share one inference when *either* an `#@effects`
    // assertion or an `await` appears anywhere in the project.
    // The NS-A4 comparator-contract gate (E119, docs/stdlib-spec.md §4b,
    // issue #1110 — extended to the fn-value verb trio `map`/`filter`/
    // `fold` by issue #1679, §4) rides the same whole-project effect table
    // with the same laziness: a project with no
    // `sort_by`/`sorted_by`/`map`/`filter`/`fold` site whose callback is an
    // inline `#fn` literal or (issue #1887) a native bare-name reference
    // never triggers effect inference for it.
    let effects_files: Vec<(FileId, &HirFile)> = files
        .iter()
        .filter(|(_, _, _, checks)| checks.effects)
        .map(|&(id, hir, ..)| (id, hir))
        .collect();
    let needs_effects = effects_files.iter().any(|&(_, hir)| {
        hir_has_effects_assertion(hir)
            || await_purity::hir_has_await(hir)
            || comparator_contract::hir_has_comparator_site(hir)
    });
    if needs_effects {
        let rows = infer::effects_project(&hir_inputs, index, resolutions, host.manifest);
        let scopes = import_scopes(&effects_files, index);
        let methods = ufcs::to_lir_lookup(&ufcs_table);
        for &(file_id, hir) in &effects_files {
            // Import-scoped resolution (issue #881, the T2 follow-up to
            // M-2d/#790): the assertion's own `reads`/`writes`/`calls` clause
            // names must resolve through this file's own declared module +
            // imports, exactly like every other reference does — see
            // `effects_assertions::check`'s doc.
            diagnostics.extend(effects_assertions::check(
                file_id,
                hir,
                index,
                &scopes[&file_id],
                &rows,
            ));
            // The `await` purity gate resolves each condition's calls through
            // this file's own resolution records (`resolutions` carries file
            // provenance, filtered inside `await_purity::check`).
            diagnostics.extend(await_purity::check(
                file_id,
                hir,
                index,
                resolutions,
                &methods,
                &rows,
            ));
            // The NS-A4 comparator-contract gate (E119) — same resolution
            // discipline, judging the comparators of `sort_by`/`sorted_by`
            // and the fn-value verb trio's callbacks (`map`/`filter`/
            // `fold`, issue #1679) — named by an inline `#fn(target)`
            // literal or, since issue #1887, a native bare-name reference —
            // against their target's row.
            diagnostics.extend(comparator_contract::check(
                file_id,
                hir,
                index,
                resolutions,
                &rows,
                &|range| {
                    let verdict = ufcs_table.at(file_id, range);
                    matches!(verdict, Some(UfcsVerdict::PreludeDesugar { .. }))
                },
            ));
        }
    }

    // #2179 the `@[convention]` no-world-reads fence (`E182`,
    // docs/decision-log.md 2026-08-06 "No-world-reads fence: analyzer
    // effect-row check; unclassified externals are diagnosed"). Lazy on
    // the same shape every other pass here uses: a file with no declared
    // claim handler (`hir.claim_handlers.is_empty()`) is skipped inside
    // `no_world_reads::check` itself, so a project with no `@[convention]`
    // handler anywhere pays nothing. `symbol_meta` is already the fully
    // merged externals table by this point (value metas merged above, but
    // `no_world_reads` only reads externals' `kind`, which
    // `external_meta_diagnostics` alone already populated).
    for &(file_id, hir, ..) in files {
        diagnostics.extend(no_world_reads::check(
            file_id,
            hir,
            &hir_inputs,
            index,
            resolutions,
            &symbol_meta,
        ));
    }

    diagnostics.extend(ufcs_diagnostics);

    (diagnostics, symbol_meta)
}

/// The B3a UFCS verdict side table for a project (issue #1482, D2): the
/// `node → resolved target` channel LIR lowering reads to choose between
/// emitting a call through a field's value and emitting the desugared free
/// call `name(recv, args)`, and that IDE hover/go-to-def reads to name the
/// real target of a method-call-shaped site.
///
/// Split out from [`whole_project_diagnostics`] — which keeps the same
/// pass's *diagnostics* — because the two consumers want opposite halves of
/// one result and neither should pay for the other's.
#[must_use]
pub fn ufcs_resolution(
    files: &[(FileId, &HirFile)],
    index: &SymbolIndex,
    resolutions: &ResolutionMap,
    inference: &InferenceResult,
) -> (UfcsTable, Vec<Diagnostic>) {
    ufcs::resolve(files, index, resolutions, inference)
}

/// The B1 `or`-coalescing typing side table for a project (issue #1492):
/// the `chain root → per-step operand/result types` channel LIR lowering
/// reads to choose a chain's code shape — "inner stays `Option`" vs
/// "unwrap at the end" — instead of re-deriving the answer from syntax it
/// cannot see through (a call's return type, a `VAR`'s declared type).
///
/// Keyed by [`brink_ir::hir::expr_span`] of the chain root, the derivation
/// both sides share — since issue #1517, the root `Expr::Infix`'s own
/// `Provenance` range, so every chain root in a file is separately
/// addressable. See [`CoalesceChain`] for the step order and `coalesce`'s
/// module doc for why absence (an ill-typed chain the pass abandoned) is
/// always safe — the consumer falls back to the runtime check, which is
/// what gradual mode does regardless.
///
/// Split out from [`whole_project_diagnostics`] — which keeps the same
/// pass's `E066` *diagnostics* — exactly as [`ufcs_resolution`] is, and for
/// the same reason: the two consumers want opposite halves of one result.
///
/// Unlike [`ufcs_resolution`] (whose diagnostics run unconditionally inside
/// [`whole_project_diagnostics`]), the `E066` diagnostics this function
/// also returns are **strict-mode-only by convention, not by construction**:
/// production code reaches them only from `strict::check`, which runs for
/// strictly typed files only (see `coalesce::resolve`'s own doc), but
/// this function itself performs no such gate — it walks every file
/// unconditionally. A caller that surfaces its `Vec<Diagnostic>` without
/// checking [`Checks::strict_types`] itself would emit strict-only
/// `E066` under `types = gradual`.
#[must_use]
pub fn coalesce_types(
    files: &[(FileId, &HirFile)],
    index: &SymbolIndex,
    inference: &InferenceResult,
    resolutions: &ResolutionMap,
) -> (CoalesceTable, Vec<Diagnostic>) {
    coalesce::resolve(files, index, inference, resolutions)
}

/// Owned form of [`brink_ir::lir::AnalyzerTables`] (issue #1527) — every
/// analyzer side-table LIR lowering reads, held by value instead of by the
/// borrowed references `AnalyzerTables` itself carries. A caller builds one
/// of these (via [`assemble_analyzer_tables`]) and then borrows its fields
/// into an `AnalyzerTables` at the lowering call site, exactly as
/// `brink-db`'s two salsa queries already borrow their own owned
/// `UfcsLookup`/`CoalesceLookup` locals.
#[derive(Debug, Clone, Default)]
pub struct AnalyzerTablesOwned {
    /// B3a UFCS (issue #1506) — see [`brink_ir::lir::UfcsLookup`]'s own doc.
    pub ufcs: brink_ir::lir::UfcsLookup,
    /// B1 `or`-coalescing (issue #1492) — see [`brink_ir::lir::CoalesceLookup`]'s own doc.
    pub coalesce: brink_ir::lir::CoalesceLookup,
}

impl AnalyzerTablesOwned {
    /// Borrow this owned bundle into the [`brink_ir::lir::AnalyzerTables`]
    /// lowering actually takes — the one place that borrow is assembled
    /// (issue #1528's review finding). Field-by-field construction at each
    /// call site meant a third `AnalyzerTables` field would compile-error at
    /// the call site instead of here, and the cheapest silencer there is a
    /// throwaway default value rather than actually wiring the new table —
    /// exactly the silent-empty-table failure this whole function exists to
    /// prevent. Keeping the borrow here means a new field's compile error
    /// lands next to this assembly instead.
    #[must_use]
    pub fn as_tables(&self) -> brink_ir::lir::AnalyzerTables<'_> {
        brink_ir::lir::AnalyzerTables {
            ufcs: &self.ufcs,
            coalesce: &self.coalesce,
        }
    }
}

/// Assemble every analyzer side-table LIR lowering needs, from scratch, in
/// one whole-project pass — **the one path a caller with no salsa layer of
/// its own must use** (issue #1528).
///
/// Before this function existed, `brink-test-harness`'s `corpus.rs` hand-
/// rolled this assembly itself: one `if project_has_*` block per table,
/// each independently re-running [`infer_project`] — a *third* parallel
/// implementation of the same gate-then-translate pattern `brink-db`'s two
/// salsa queries (`ufcs_resolution_query`, `coalesce_types_query`) already
/// each implement for their own table. That meant a future side-table (the
/// v6/Step work) had to be *remembered* in three places at once — miss the
/// harness's copy and lowering there silently got an empty table for it: a
/// compiling, green-tested, wrong-coverage bug, the same silent-drop class
/// this repo always treats as a bug. Extending *this* function is the fix
/// for every salsa-free caller: it is the one place such a caller's
/// gate+translate needs adding, mirroring how
/// [`brink_ir::lir::AnalyzerTables`] (issue #1527) is the one place a
/// future table needs adding to lowering's own signature. `brink-db`'s two
/// queries stay separate `#[salsa::tracked]` functions on purpose — each
/// needs its own independent memoization/backdating cutoff, which a single
/// bundled query would collapse — but both continue to call the exact same
/// translation primitives this function composes
/// ([`ufcs_resolution`]/[`coalesce_types`]/[`ufcs_lir_lookup`]/
/// [`coalesce_lir_lookup`]), so the two paths can't drift on *how* a table
/// is computed, only on *when* (memoized vs. every call).
///
/// Lazy exactly like each table already was individually: [`infer_project`]
/// runs at most once — shared across every table that needs it, unlike the
/// old per-table harness blocks which each ran their own copy — and only if
/// some table's structural gate ([`project_has_ufcs_call`] or
/// [`project_has_coalesce`]) found something to resolve. A project using
/// neither feature (every ink-dialect project, by construction — both
/// features are native-frontend-only) pays nothing and returns the
/// all-empty default.
#[must_use]
pub fn assemble_analyzer_tables(
    files: &[(FileId, &HirFile)],
    index: &SymbolIndex,
    resolutions: &ResolutionMap,
    host_manifest: Option<&HostManifest>,
    inline_docs: &BTreeMap<(SymbolKind, String), DocBlock>,
) -> AnalyzerTablesOwned {
    let needs_ufcs = files
        .iter()
        .any(|&(_, hir)| ufcs::project_has_ufcs_call(hir));
    let needs_coalesce = files
        .iter()
        .any(|&(_, hir)| coalesce::project_has_coalesce(hir));

    let inference = if needs_ufcs || needs_coalesce {
        Some(infer::infer_project(
            files,
            index,
            resolutions,
            host_manifest,
            inline_docs,
        ))
    } else {
        None
    };

    let ufcs = match (&inference, needs_ufcs) {
        (Some(inference), true) => {
            let (table, _ufcs_diagnostics) = ufcs_resolution(files, index, resolutions, inference);
            ufcs_lir_lookup(&table)
        }
        _ => brink_ir::lir::UfcsLookup::new(),
    };

    let coalesce = match (&inference, needs_coalesce) {
        (Some(inference), true) => {
            let (table, _e066_diagnostics) = coalesce_types(files, index, inference, resolutions);
            coalesce_lir_lookup(&table)
        }
        _ => brink_ir::lir::CoalesceLookup::new(),
    };

    AnalyzerTablesOwned { ufcs, coalesce }
}

/// Cheap structural scan: does any knot/stitch in `hir` carry a
/// `#@effects(…)` assertion? The laziness gate for
/// [`whole_project_diagnostics`]'s exceedance pass — avoids running
/// [`infer::effects_project`] at all for a project that never uses the
/// directive.
fn hir_has_effects_assertion(hir: &HirFile) -> bool {
    hir.knots.iter().any(|k| {
        k.effects_assertion.is_some() || k.stitches.iter().any(|s| s.effects_assertion.is_some())
    })
}

/// Assemble the final [`AnalysisResult`] from the already-computed layer-2
/// pieces (index + per-file resolutions), running the remaining passes:
/// per-file diagnostic contributors ([`per_file_diagnostics`]) for every
/// file, then the whole-project contributors
/// ([`whole_project_diagnostics`]).
///
/// Query-shaped seam for the scripting substrate: `brink-db`'s salsa
/// `analysis_query` composes [`symbol_index`] and per-file [`resolve`]
/// queries, then the decomposed per-file/whole-project queries this
/// function's two halves wrap (issue #632 / FG-3) — the same sequence this
/// function runs, in the same order, so the query-composed result is
/// identical to the monolithic one by construction (pinned by
/// `query_equivalence.rs`).
///
/// `strict_inference`: see [`whole_project_diagnostics`]'s doc — forwarded
/// unchanged.
///
/// `scopes` (issue #2272): the same per-file declared-module [`ImportScope`]
/// map `analyze_with_modules`'s own resolution loop just built while
/// calling [`resolve`] — reused here rather than re-derived, so
/// `per_file_diagnostics`'s referrer-scoped checks agree with `resolve`'s
/// own resolution on identical scope. A file missing from the map (not
/// possible from `brink-db`'s call site, which inserts
/// one entry per file in `files`) falls back to [`ImportScope::default`] —
/// the pre-#2272, map-free behavior — rather than panicking.
pub fn finish_analysis(
    files: &[(FileId, &HirFile, &SymbolManifest, Checks)],
    index: Arc<SymbolIndex>,
    resolutions: ResolutionMap,
    mut diagnostics: Vec<Diagnostic>,
    host: HostChecks<'_>,
    strict_inference: Option<&infer::InferenceResult>,
    scopes: &BTreeMap<FileId, ImportScope>,
) -> AnalysisResult {
    let default_scope = ImportScope::default();
    for &(file_id, hir, manifest, checks) in files {
        let file_resolutions: ResolutionMap = resolutions
            .iter()
            .filter(|r| r.file == file_id)
            .cloned()
            .collect();
        let scope = scopes.get(&file_id).unwrap_or(&default_scope);
        diagnostics.extend(per_file_diagnostics(
            file_id,
            hir,
            manifest,
            &file_resolutions,
            &index,
            checks,
            host.manifest,
            scope,
        ));
    }

    let (whole_diagnostics, symbol_meta) =
        whole_project_diagnostics(files, &index, &resolutions, host, strict_inference);
    diagnostics.extend(whole_diagnostics);

    AnalysisResult {
        index,
        resolutions,
        diagnostics,
        symbol_meta,
    }
}

/// Collect inline `///` docs across all files, keyed by `(kind, declared name)`.
fn collect_inline_docs(
    files: &[(FileId, &SymbolManifest)],
) -> BTreeMap<(SymbolKind, String), DocBlock> {
    let mut out = BTreeMap::new();
    for &(_id, manifest) in files {
        for (key, doc) in &manifest.docs {
            out.insert(key.clone(), doc.clone());
        }
    }
    out
}

/// Build lookup maps from the registered manifest: semantic types by name and
/// registered externals by name.
fn manifest_maps(
    manifest: Option<&HostManifest>,
) -> (
    BTreeMap<String, SemanticTypeDef>,
    BTreeMap<String, &ManifestExternal>,
) {
    let mut types = BTreeMap::new();
    let mut registered = BTreeMap::new();
    if let Some(manifest) = manifest {
        for ty in &manifest.types {
            types.insert(ty.name.clone(), ty.clone());
        }
        for ext in &manifest.externals {
            registered.insert(ext.name.clone(), ext);
        }
    }
    (types, registered)
}

#[cfg(test)]
mod tests {
    //! End-to-end coverage for #339: host semantic types (`///` `@param`
    //! tags referencing host vocabulary, e.g. `actor_id`) must not block
    //! compilation when no `HostManifest` is registered, while a registered
    //! manifest keeps full checking (a genuinely unknown type still errors).

    use brink_ir::{BaseType, HostManifest, SemanticTypeDef};

    use super::{
        Checks, FileId, HostChecks, ImportScope, ModuleMap, SemanticTypeDiagnosticSeverity,
        analyze, analyze_with, per_file_diagnostics, resolve, symbol_index, test_support,
    };

    /// The piece composition for a rule set — the #1358
    /// pins below used to exercise the `analyze_with_modules` monolith's
    /// flag threading; the monolith retired with option A total
    /// (2026-08-24), and the flag now lives only on the pieces, so the pins
    /// hold the composed pieces to the same contract.
    fn analyze_composed(
        files: &[(FileId, &super::HirFile, &super::SymbolManifest)],
        modules: &ModuleMap,
        checks: Checks,
    ) -> super::AnalysisResult {
        let manifest_inputs: Vec<_> = files.iter().map(|&(id, _hir, m)| (id, m, checks)).collect();
        let (index, mut diagnostics) =
            super::symbol_index_with_modules(&manifest_inputs, modules, &super::Stories::default());
        let mut resolutions = brink_ir::ResolutionMap::new();
        let mut scopes = std::collections::BTreeMap::new();
        for &(file_id, hir, manifest) in files {
            let declared_module = match modules.get(&file_id) {
                Some(resolved) => resolved.declared.then(|| resolved.name.clone()),
                None => hir.module.as_ref().map(|m| m.name.clone()),
            };
            let scope = ImportScope::new(declared_module, &hir.imports);
            let (file_map, file_diags) = resolve(file_id, manifest, &index, &scope);
            resolutions.extend(std::sync::Arc::unwrap_or_clone(file_map));
            diagnostics.extend(file_diags);
            scopes.insert(file_id, scope);
        }
        let files: Vec<_> = files
            .iter()
            .map(|&(id, hir, m)| (id, hir, m, checks))
            .collect();
        super::finish_analysis(
            &files,
            index,
            resolutions,
            diagnostics,
            HostChecks::default(),
            None,
            &scopes,
        )
    }

    /// ink with an `EXTERNAL` whose param is typed with a host semantic type
    /// (`actor_id`) — exactly the `host.ink`-generated shape from the issue.
    const SRC: &str = "\
/// @param who {actor_id}
EXTERNAL add_state(who)
";

    fn lower(src: &str) -> (brink_ir::hir::HirFile, brink_ir::SymbolManifest) {
        let parsed = brink_syntax::parse(src);
        let tree = parsed.tree();
        let (hir, manifest, diags) = brink_frontend_ink::lower(FileId(0), &tree);
        assert!(diags.is_empty(), "lowering diagnostics: {diags:?}");
        (hir, manifest)
    }

    #[test]
    fn host_semantic_type_compiles_host_free_with_no_manifest() {
        let (hir, manifest) = lower(SRC);
        // `analyze()` uses `HostChecks::default()` — no host manifest —
        // matching the real "no HostManifest registered" consumer path
        // (`compileProject()` with no `setHostManifest` call).
        let result = analyze(&[(FileId(0), &hir, &manifest)]);
        assert!(
            result.diagnostics.is_empty(),
            "host-free compile must not error on unknown semantic types: {:?}",
            result.diagnostics
        );
    }

    #[test]
    fn host_semantic_type_still_checked_once_manifest_registered() {
        let (hir, manifest) = lower(SRC);
        let host_manifest = HostManifest {
            markup: Vec::new(),
            externals: Vec::new(),
            types: vec![SemanticTypeDef {
                name: "actor_id".to_string(),
                base: BaseType::String,
                constraint: None,
                values: None,
                widget: None,
            }],
        };
        let checks = test_support::STRICT_INK;
        let host = HostChecks {
            manifest: Some(&host_manifest),
            ..HostChecks::default()
        };
        let result = analyze_with(&[(FileId(0), &hir, &manifest)], checks, host);
        assert!(
            result.diagnostics.is_empty(),
            "known semantic type resolves cleanly: {:?}",
            result.diagnostics
        );
    }

    #[test]
    fn genuinely_unknown_type_still_errors_when_manifest_registered() {
        // Same shape, but the registered manifest does NOT define `actor_id`
        // — a manifest being present makes checking fully binding again.
        let (hir, manifest) = lower(SRC);
        let checks = test_support::STRICT_INK;
        let host = HostChecks {
            manifest: Some(&HostManifest::default()),
            ..HostChecks::default()
        };
        let result = analyze_with(&[(FileId(0), &hir, &manifest)], checks, host);
        assert_eq!(
            result
                .diagnostics
                .iter()
                .filter(|d| d.code == brink_ir::DiagnosticCode::E040)
                .count(),
            1,
            "manifest registered but type unknown: E040 still fires: {:?}",
            result.diagnostics
        );
    }

    /// #532: `semantic_type_check` defaults to `Tolerant`, matching the
    /// #339/#527 default-tolerant behavior — an explicit `Tolerant` opt-in
    /// behaves identically to the unset default.
    #[test]
    fn semantic_type_check_default_is_tolerant() {
        let (hir, manifest) = lower(SRC);
        let checks = test_support::STRICT_INK;
        let host = HostChecks {
            semantic_type_check: SemanticTypeDiagnosticSeverity::Tolerant,
            ..HostChecks::default()
        };
        let result = analyze_with(&[(FileId(0), &hir, &manifest)], checks, host);
        assert!(
            result.diagnostics.is_empty(),
            "Tolerant (default) with no manifest: no E040: {:?}",
            result.diagnostics
        );
    }

    /// #532: raising `semantic_type_check` to `Error` re-enables strict
    /// checking even with no manifest registered — a host can catch typo'd
    /// semantic-type tags before wiring up a full manifest.
    #[test]
    fn semantic_type_check_error_diagnoses_with_no_manifest() {
        let (hir, manifest) = lower(SRC);
        let checks = test_support::STRICT_INK;
        let host = HostChecks {
            semantic_type_check: SemanticTypeDiagnosticSeverity::Error,
            ..HostChecks::default()
        };
        let result = analyze_with(&[(FileId(0), &hir, &manifest)], checks, host);
        assert_eq!(
            result
                .diagnostics
                .iter()
                .filter(|d| d.code == brink_ir::DiagnosticCode::E040)
                .count(),
            1,
            "Error with no manifest: E040 still fires: {:?}",
            result.diagnostics
        );
    }

    /// #532: the lever composes with a registered manifest that defines the
    /// type — a known type never diagnoses regardless of severity.
    #[test]
    fn semantic_type_check_error_with_known_type_in_manifest_is_clean() {
        let (hir, manifest) = lower(SRC);
        let host_manifest = HostManifest {
            markup: Vec::new(),
            externals: Vec::new(),
            types: vec![SemanticTypeDef {
                name: "actor_id".to_string(),
                base: BaseType::String,
                constraint: None,
                values: None,
                widget: None,
            }],
        };
        let checks = test_support::STRICT_INK;
        let host = HostChecks {
            manifest: Some(&host_manifest),
            semantic_type_check: SemanticTypeDiagnosticSeverity::Error,
            ..HostChecks::default()
        };
        let result = analyze_with(&[(FileId(0), &hir, &manifest)], checks, host);
        assert!(
            result.diagnostics.is_empty(),
            "known type resolves cleanly regardless of severity: {:?}",
            result.diagnostics
        );
    }

    // ── TM-3 (#619): strict policy end-to-end through analyze_with ──

    fn lower_one(src: &str) -> (brink_ir::hir::HirFile, brink_ir::SymbolManifest) {
        let parsed = brink_syntax::parse(src);
        let (hir, manifest, diags) = brink_frontend_ink::lower(FileId(0), &parsed.tree());
        assert!(diags.is_empty(), "lowering diagnostics: {diags:?}");
        (hir, manifest)
    }

    /// The dialect-keyed default (issue #1127, ruled 2026-07-19). Under
    /// `strict-ink`, an unset `types` resolves gradual FOREVER — the same
    /// source, `types` never set, must produce results identical to a build
    /// that predates TM-3 entirely: no `E064`/`E065`/`E066`, and `E063`
    /// stays un-auto-invoked (the #618/PR#640 ruling, untouched — the
    /// oracle corpus is anchored to this). Under `brink`, the same unset
    /// `types` now resolves strict, so the Unknown-escape check fires;
    /// explicit `Gradual` remains the opt-out knob and restores silence.
    #[test]
    fn types_default_is_dialect_keyed() {
        let src = "=== noop(x) ===\nHello.\n-> DONE\n";
        let (hir, manifest) = lower_one(src);

        // strict-ink + unset types: gradual, byte-identical forever.
        let checks = test_support::STRICT_INK;
        let host = HostChecks::default();
        let result = analyze_with(&[(FileId(0), &hir, &manifest)], checks, host);
        assert!(
            result.diagnostics.is_empty(),
            "strict-ink (default types = gradual) must stay silent: {:?}",
            result.diagnostics
        );

        // brink + unset types: strict — the Unknown-escape check fires.
        let checks = test_support::EXTENDED_INK;
        let host = HostChecks::default();
        let result = analyze_with(&[(FileId(0), &hir, &manifest)], checks, host);
        assert!(
            result
                .diagnostics
                .iter()
                .any(|d| d.code == brink_ir::DiagnosticCode::E065),
            "brink (default types = strict) must flag the Unknown escape: {:?}",
            result.diagnostics
        );

        // brink + explicit gradual: the opt-out knob restores silence.
        let checks = test_support::GRADUAL_EXTENDED_INK;
        let host = HostChecks::default();
        let result = analyze_with(&[(FileId(0), &hir, &manifest)], checks, host);
        assert!(
            result.diagnostics.is_empty(),
            "brink + explicit gradual opt-out must stay silent: {:?}",
            result.diagnostics
        );
    }

    #[test]
    fn strict_with_strict_ink_dialect_is_a_config_error_and_nothing_else_runs() {
        let src = "=== noop(x) ===\nHello.\n-> DONE\n";
        let (hir, manifest) = lower_one(src);
        let checks = Checks {
            strict_types: super::StrictTypes::Unavailable,
            ..test_support::STRICT_INK
        };
        let host = HostChecks::default();
        let result = analyze_with(&[(FileId(0), &hir, &manifest)], checks, host);
        let strict_diags: Vec<_> = result
            .diagnostics
            .iter()
            .filter(|d| {
                matches!(
                    d.code,
                    brink_ir::DiagnosticCode::E064
                        | brink_ir::DiagnosticCode::E065
                        | brink_ir::DiagnosticCode::E066
                )
            })
            .collect();
        assert_eq!(
            strict_diags.len(),
            1,
            "exactly the one config error, nothing else: {:?}",
            result.diagnostics
        );
        assert_eq!(strict_diags[0].code, brink_ir::DiagnosticCode::E064);
    }

    #[test]
    fn strict_with_brink_dialect_surfaces_unknown_escape_as_a_compile_error() {
        let src = "=== noop(x) ===\nHello.\n-> DONE\n";
        let (hir, manifest) = lower_one(src);
        let checks = test_support::EXTENDED_INK;
        let host = HostChecks::default();
        let result = analyze_with(&[(FileId(0), &hir, &manifest)], checks, host);
        assert!(
            result
                .diagnostics
                .iter()
                .any(|d| d.code == brink_ir::DiagnosticCode::E065),
            "{:?}",
            result.diagnostics
        );
        assert_eq!(
            result
                .diagnostics
                .iter()
                .find(|d| d.code == brink_ir::DiagnosticCode::E065)
                .expect("checked above")
                .code
                .severity(),
            brink_ir::Severity::Error,
            "Unknown-escape is a compile error under strict, not a warning"
        );
    }

    #[test]
    fn strict_clean_project_compiles_with_no_diagnostics() {
        let src =
            "=== function heal(hp: int): int ===\n~ temp bonus: int = 5\n~ return hp + bonus\n";
        let (hir, manifest) = lower_one(src);
        let checks = test_support::EXTENDED_INK;
        let host = HostChecks::default();
        let result = analyze_with(&[(FileId(0), &hir, &manifest)], checks, host);
        assert!(result.diagnostics.is_empty(), "{:?}", result.diagnostics);
    }

    // ── per_file_diagnostics: `.brink` files skip the extension gate
    //    (issue #1348) ────────────────────────────────────────────────

    #[test]
    fn per_file_diagnostics_skips_the_extension_gate_for_native() {
        // Postfix indexing is ordinary syntax in the native grammar, but a
        // brink-extension construct the T1b gate flags (`E051`) under ink's
        // default `StrictInk` dialect. The gate must never run on `.brink`,
        // whatever `dialect` says.
        let (hir, manifest) = lower_one("~ x = a[0]\n");
        let (index, _diags) = symbol_index(&[(FileId(0), &manifest)]);
        let (resolutions, _diags) = resolve(FileId(0), &manifest, &index, &ImportScope::default());
        let diags = per_file_diagnostics(
            FileId(0),
            &hir,
            &manifest,
            &resolutions,
            &index,
            test_support::NATIVE,
            None,
            &ImportScope::default(),
        );
        assert!(
            !diags
                .iter()
                .any(|d| d.code == brink_ir::DiagnosticCode::E051),
            "native must never see the ink-only dialect gate: {diags:?}"
        );
    }

    #[test]
    fn per_file_diagnostics_runs_the_extension_gate_for_strict_ink() {
        let (hir, manifest) = lower_one("~ x = a[0]\n");
        let (index, _diags) = symbol_index(&[(FileId(0), &manifest)]);
        let (resolutions, _diags) = resolve(FileId(0), &manifest, &index, &ImportScope::default());
        let diags = per_file_diagnostics(
            FileId(0),
            &hir,
            &manifest,
            &resolutions,
            &index,
            test_support::STRICT_INK,
            None,
            &ImportScope::default(),
        );
        assert!(
            diags
                .iter()
                .any(|d| d.code == brink_ir::DiagnosticCode::E051),
            "ink must still see the dialect gate: {diags:?}"
        );
    }

    // ── The rule set reaches the per-file and whole-project passes too
    //    (issue #1358) ──────────────────────────

    /// The composed pure path — not just the `per_file_diagnostics` seam
    /// directly — must skip the ink-only T1b gate for native source.
    /// Before #1358 the choice reached only the symbol index, so this `E051`
    /// leaked into every editor surface that analyzes off-db.
    #[test]
    fn composed_native_skips_the_extension_gate() {
        let (hir, manifest) = lower_one("~ x = a[0]\n");
        let result = analyze_composed(
            &[(FileId(0), &hir, &manifest)],
            &ModuleMap::new(),
            test_support::NATIVE,
        );
        assert!(
            !result
                .diagnostics
                .iter()
                .any(|d| d.code == brink_ir::DiagnosticCode::E051),
            "native must never see the ink-only dialect gate: {:?}",
            result.diagnostics
        );
    }

    #[test]
    fn composed_strict_ink_runs_the_extension_gate() {
        let (hir, manifest) = lower_one("~ x = a[0]\n");
        let result = analyze_composed(
            &[(FileId(0), &hir, &manifest)],
            &ModuleMap::new(),
            test_support::STRICT_INK,
        );
        assert!(
            result
                .diagnostics
                .iter()
                .any(|d| d.code == brink_ir::DiagnosticCode::E051),
            "ink must still see the dialect gate: {:?}",
            result.diagnostics
        );
    }

    /// `E064` rejects `types = strict` under a non-`brink` **dialect** — an
    /// ink-only axis. A native project carries `StrictInk` by default (it
    /// has no dialect opinion), so before #1358 dialing `types = strict` on
    /// the pure path produced this spurious project-level error.
    #[test]
    fn composed_native_can_be_strictly_typed() {
        let (hir, manifest) = lower_one("=== start ===\nHello.\n-> DONE\n");
        let checks = test_support::NATIVE;
        let result = analyze_composed(&[(FileId(0), &hir, &manifest)], &ModuleMap::new(), checks);
        assert!(
            !result
                .diagnostics
                .iter()
                .any(|d| d.code == brink_ir::DiagnosticCode::E064),
            "native has no dialect to be wrong about: {:?}",
            result.diagnostics
        );
    }

    #[test]
    fn composed_strict_ink_cannot_be_strictly_typed() {
        let (hir, manifest) = lower_one("=== start ===\nHello.\n-> DONE\n");
        let checks = Checks {
            strict_types: super::StrictTypes::Unavailable,
            ..test_support::STRICT_INK
        };
        let result = analyze_composed(&[(FileId(0), &hir, &manifest)], &ModuleMap::new(), checks);
        assert!(
            result
                .diagnostics
                .iter()
                .any(|d| d.code == brink_ir::DiagnosticCode::E064),
            "ink must still get the config error: {:?}",
            result.diagnostics
        );
    }

    #[test]
    fn composed_native_is_strictly_typed() {
        let (hir, manifest) = lower_one("=== function f(x) ===\n~ return x\n");
        let result = analyze_composed(
            &[(FileId(0), &hir, &manifest)],
            &ModuleMap::new(),
            test_support::NATIVE,
        );
        let codes: Vec<_> = result.diagnostics.iter().map(|d| d.code).collect();
        assert_eq!(codes, [brink_ir::DiagnosticCode::E065; 2]);
    }

    /// The module-blind convenience wrapper stays the ink path, byte for
    /// byte — it has no `Language` classification to offer.
    #[test]
    fn analyze_stays_the_ink_arm() {
        let (hir, manifest) = lower_one("~ x = a[0]\n");
        let result = analyze(&[(FileId(0), &hir, &manifest)]);
        assert!(
            result
                .diagnostics
                .iter()
                .any(|d| d.code == brink_ir::DiagnosticCode::E051),
            "{:?}",
            result.diagnostics
        );
    }
}
