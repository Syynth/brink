# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.0.19](https://github.com/Syynth/brink/compare/brink-analyzer-v0.0.18...brink-analyzer-v0.0.19) - 2027-01-02

### Fixed

- *(brink-analyzer)* one name for two kinds of things is an error in .ink that [lints] can turn off ([#3983](https://github.com/Syynth/brink/pull/3983))
- *(brink-analyzer)* two variables, constants, lists or list items with the same name are an error that [lints] can turn off ([#3983](https://github.com/Syynth/brink/pull/3983))
- *(brink-analyzer)* two knots, stitches or labels with the same name are an error, and stories don't share names ([#3983](https://github.com/Syynth/brink/pull/3983))

### Other

- Delete the analysis of a part of a project
- cover names of two kinds in plain ink, and check its docs example
- Merge pull request #3973 from Syynth/claude/dazzling-bell-u8ycny

## [0.0.18](https://github.com/Syynth/brink/compare/brink-analyzer-v0.0.17...brink-analyzer-v0.0.18) - 2027-01-02

### Added

- *(format)* a knot lists the names of its temps, .inkb v12 ([#3905](https://github.com/Syynth/brink/pull/3905))
- *(analyzer)* a let has the type of the annotated variable it copies
- *(analyzer)* a var has the type that is written on its lambda
- *(analyzer)* a lambda's parameters take their types from its variable
- *(analyzer)* reading a field a struct does not declare is E185

### Fixed

- a setting removed from brink.toml stops applying
- *(analyzer)* a method call in an until condition can't change anything ([#3896](https://github.com/Syynth/brink/pull/3896))
- *(analyzer)* `Mood` is the one that is imported as `Mood`
- *(analyzer)* items of flags that are imported under another name ([#3915](https://github.com/Syynth/brink/pull/3915))
- *(analyzer)* tell flags with the same name apart ([#3915](https://github.com/Syynth/brink/pull/3915))
- *(analyzer)* names that a file can see come first (#1967, #3917)
- *(analyzer)* the items of public flags can be used in other files ([#3917](https://github.com/Syynth/brink/pull/3917))
- *(analyzer)* say which struct is meant when two have the same name
- *(analyzer)* tell structs with the same name apart ([#3914](https://github.com/Syynth/brink/pull/3914))
- *(analyzer)* look names up from a `.brink` file's own module ([#2990](https://github.com/Syynth/brink/pull/2990))
- *(analyzer)* a global that starts with a name has that value's type
- *(analyzer)* `a.map(f)` needs a pure function, like `map(a, f)`
- *(analyzer)* the strict checks know the types of calls and operators
- *(analyzer)* strict types know what built-in functions take and give
- *(analyzer)* a field of a value that isn't a struct is E185
- *(analyzer)* name the mistake when a local is used where it isn't visible
- *(analyzer)* a block's variable hides a global only where it is visible
- *(analyzer)* reject brink syntax in strict ink VAR and CONST values
- *(analyzer)* the lambda of a top-level var is checked like one in a function
- *(analyzer)* a part of a type that isn't known takes any value
- *(analyzer)* a copy of a parameter has the type that is written on it
- *(analyzer)* the checks after inference know a lambda's own variables
- *(analyzer)* report unknown type names wherever a type is written
- *(analyzer)* refuse an index that can never work
- *(analyzer)* check the arguments of diverts, tunnels, threads and #fn
- *(analyzer)* a story's files share the temps outside its knots
- *(ir)* included files play where their INCLUDE stands
- *(ir)* the story goes past deeper choices right under a gather
- *(analyzer)* nested choices that all divert count as a divert
- *(runtime)* ink operators and list functions take values of different types
- *(analyzer)* `(-> x)` declares its parameter's type under strict typing
- divert to a target held in a variable
- *(analyzer)* check content before a file's first knot under strict typing
- *(analyzer)* type the results of ink's own functions
- *(analyzer)* read elements with their declared type
- *(analyzer)* use annotations for unknown element types
- *(analyzer)* accept vector maths under strict typing
- *(analyzer)* a struct field read has the field's declared type

### Other

- A live project answers from snapshots, and its names need no types
- gather the project's rules into brink-environment
- Merge remote-tracking branch 'origin/main' into claude/ink-layout
- Merge remote-tracking branch 'origin/main' into claude/dazzling-bell-u8ycny
- Merge remote-tracking branch 'origin/main' into claude/dazzling-bell-u8ycny
- *(ir)* files no longer say which language they came from
- *(db)* the project's settings live in brink-db
- *(analyzer)* the caller passes in the words for messages
- *(ir)* the frontend says what a bare function name means
- Merge branch 'main' into claude/quirky-albattani-d53an4
- Merge branch 'main' into claude/dazzling-bell-u8ycny
- Merge pull request #3862 from Syynth/claude/quirky-albattani-d53an4
- decide which checks a file gets in one place
- keep the functions this batch touched within the length limit
- *(db)* index a file's resolutions once, not once per knot
- *(analyzer)* drop a lint exemption infer_expr no longer needs
- *(brink-analyzer)* stop scanning the whole index once per knot
- *(brink-analyzer)* partition the call graph in linear time
- repeat the DefaultHasher ban in every crate-local clippy.toml ([#3740](https://github.com/Syynth/brink/pull/3740))
- mint every DefinitionId through IdHasher ([#3740](https://github.com/Syynth/brink/pull/3740))
- compile each crate's integration tests as one binary
- bump the pinned toolchain to Rust 1.100.0
- register struct references nested in generic and fn types ([#2992](https://github.com/Syynth/brink/pull/2992))
- check host-manifest regex constraints ([#3683](https://github.com/Syynth/brink/pull/3683))
- E098 names the whole type ([#2755](https://github.com/Syynth/brink/pull/2755))
- spell the option type `Option<T>` ([#2813](https://github.com/Syynth/brink/pull/2813))
- bump the pinned toolchain to Rust 1.99.0 ([#3620](https://github.com/Syynth/brink/pull/3620))

## [0.0.17](https://github.com/Syynth/brink/compare/brink-analyzer-v0.0.16...brink-analyzer-v0.0.17) - 2026-09-12

### Added

- *(debug-info)* `synthetic` flag on locals rows, hidden by the studio
- *(compiler)* compat-deny diagnostic tier; E194 for knot temp read from stitch
- *(compiler,runtime)* E193 for undominated `~ temp` reads; resolve them to the slot (#3354, #3362)
- *(lir)* thread source provenance through lir::Expr (issue #3183 D5 remainder)
- *(debug)* emit SectionKind::DebugInfo (0x11) — D6 bytecode offset -> source range map

### Fixed

- *(brink-project-config)* validate [fix] table codes, warn on unrecognized ([#3447](https://github.com/Syynth/brink/pull/3447))
- *(brink-analyzer)* E194 must fire on plain writes, not just reads
- *(brink-analyzer)* E193 speaks the author's own surface vocabulary
- *(ir,analyzer)* anonymous-id counters go weave-block-local; labels anchor subtrees
- *(ide,analyzer)* name the RNG cell `rng` instead of leaking its handle
- *(3181)* apply adversarial review findings — span regression + wrong choice locations
- `[lints] allow` suppresses the diagnostic, and advisory codes are overridable ([#3175](https://github.com/Syynth/brink/pull/3175))

### Other

- *(fix-policy)* fix reviewer-flagged stale/orphaned pointers on #3447

## [0.0.16](https://github.com/Syynth/brink/compare/brink-analyzer-v0.0.15...brink-analyzer-v0.0.16) - 2026-08-25

### Added

- *(analysis)* option A total — the off-db monolith is deleted; LSP rides the subset query

## [0.0.15](https://github.com/Syynth/brink/compare/brink-analyzer-v0.0.11...brink-analyzer-v0.0.15) - 2026-08-23

### Added

- *(brink-analyzer)* E188 warns when a STRUCT name collides with a reserved builtin/tower type
- *(brink-analyzer)* E182 no-world-reads fence for @[convention] handlers ([#2179](https://github.com/Syynth/brink/pull/2179))
- *(brink-analyzer,brink-db,brink-ide,brink-lsp,brink-web)* wire the harvest index into cue-name completion ([#2134](https://github.com/Syynth/brink/pull/2134))
- *(brink-analyzer)* add screenplay to BUILTIN_ELEMENT_PRESETS now that #1720 shipped
- *(brink-analyzer)* validate `[project] elements` preset names against a closed set ([#1874](https://github.com/Syynth/brink/pull/1874))
- *(brink-ir,brink-analyzer,brink-runtime)* block capture for @[element(..., block)] ([#1839](https://github.com/Syynth/brink/pull/1839))
- *(brink-analyzer)* give `content` a resolvable Ty in the native type system
- *(lang)* type-name conformance sweep — angle brackets + Uppercase non-primitives, Option<T>/Weighted<T> annotatable ([#1552](https://github.com/Syynth/brink/pull/1552))
- *(compiler)* manifest-validated markup vocabulary (§4.2 second half)
- *(brink-analyzer)* §6.1 row variables on fn-typed params (part of #1680)
- *(brink-ir)* lower inline markup spans to ContentPart::Span ([#1716](https://github.com/Syynth/brink/pull/1716))
- *(stdlib)* the pure fn-value verb trio map/filter/fold (part of #1679)
- *(analyzer)* dual-reading `use`/`IMPORT` trailing segments ([#1592](https://github.com/Syynth/brink/pull/1592))
- *(brink-ir)* @[allow(Exxx)] source-level diagnostic suppression ([#1161](https://github.com/Syynth/brink/pull/1161))
- *(brink-ir)* per-branch source spans on CondBranch/SequenceBranch ([#404](https://github.com/Syynth/brink/pull/404))
- *(stdlib)* rename seq remove-by-index to `remove_at` ([#1484](https://github.com/Syynth/brink/pull/1484)) ([#1501](https://github.com/Syynth/brink/pull/1501))
- *(analyzer)* record `or`-coalescing types for LIR lowering ([#1492](https://github.com/Syynth/brink/pull/1492))
- *(analyzer)* B3a UFCS resolution — type-directed field-wins-else-free-fn ([#1482](https://github.com/Syynth/brink/pull/1482))
- *(brink-ir,brink-syntax-native)* B2 two-binding `for k, v` map iteration ([#1461](https://github.com/Syynth/brink/pull/1461))
- *(brink-cli,brink-analyzer,brink-environment)* CLI/API override tier for lint levels ([#1373](https://github.com/Syynth/brink/pull/1373))
- *(diagnostics)* brink.toml [lints] control plane — per-code severity + deny-warnings ([#1160](https://github.com/Syynth/brink/pull/1160))
- *(environment)* reify the compilation Environment + Project/SourceTree producer ([#1306](https://github.com/Syynth/brink/pull/1306))
- *(brink-analyzer,brink-db)* B0.9 close — native strict-only enforcement point
- *(brink-analyzer,brink-ir)* B0.9 native accept-list admission gate ([#1179](https://github.com/Syynth/brink/pull/1179))
- *(NS-A9)* dialect-keyed type-policy default via resolve_type_policy seam
- *(NS-A8)* protocol fence (E118), analyzer typing, tests, tier1 case, changeset (rebuild 2/3)
- *(NS-A5)* ranges as a real Value kind + the inhabited-range refinement ([#1111](https://github.com/Syynth/brink/pull/1111))
- *(NS-A6)* rng-as-cell — the RNG formalized, draws are writes, the rand verbs ([#1112](https://github.com/Syynth/brink/pull/1112))
- *(NS-A2)* effect-row extension — emits + tags + faults ([#1108](https://github.com/Syynth/brink/pull/1108))
- *(NS-A1)* Option[T] as the third parameterized builtin ([#1107](https://github.com/Syynth/brink/pull/1107))
- *(brink-analyzer)* T2 §8 precision rung — narrow effect rows at known indirect/value call sites ([#872](https://github.com/Syynth/brink/pull/872))
- *(analyzer,db)* await-condition purity gate (E105) built on the effects machinery
- *(ir,analyzer)* await HIR lowering, strict-ink gate (E051), LIR fence (E052)
- *(compiler)* T2-2 `#@effects(…)` assertion surface + exceedance error ([#861](https://github.com/Syynth/brink/pull/861))
- *(analyzer)* T2-1 effect-row inference substrate (advisory)
- *(t1e-2)* real MakeProjection/ProjRead/ProjWrite lowering + persistence
- *(compiler)* T1e-1 path-projection grammar + HIR + analyzer ([#831](https://github.com/Syynth/brink/pull/831))
- *(analyzer)* M-2d import-scoped resolution — relax the #784/#793 E096 stopgap ([#790](https://github.com/Syynth/brink/pull/790))
- *(compiler,format,runtime)* M-3 renames — #@was, alias table, rehydration miss-path
- *(analyzer)* M-2 import well-formedness + cross-module #@private enforcement
- *(compiler)* M-2 visibility model + HIR imports + §7 diagnostics
- *(compiler)* M-1 module name model — (module, name) DefinitionId, #@module directive ([#758](https://github.com/Syynth/brink/pull/758))
- *(t1c-3)* bind stdlib intrinsic, fn-value display form, structural equality
- *(t1c)* T1c-2 — lower/execute/persist #fn function values ([#700](https://github.com/Syynth/brink/pull/700))
- *(analyzer)* #fn typing consumes the bound prefix; strict call checking through fn values ([#699](https://github.com/Syynth/brink/pull/699))
- *(analyzer)* Ty::Fn lattice point + fn(T…): R boundary annotations (E062 retired) ([#699](https://github.com/Syynth/brink/pull/699))
- *(analyzer)* #fn creation-site diagnostics E079/E080/E081 ([#699](https://github.com/Syynth/brink/pull/699))
- *(analyzer)* dialect-gate #fn under strict-ink (E051) ([#699](https://github.com/Syynth/brink/pull/699))
- *(ir)* Expr::FnLiteral HIR + non-suppressible T1c-1 lowering fence ([#699](https://github.com/Syynth/brink/pull/699))
- *(runtime,analyzer)* int()/float()/string() conversion intrinsics ([#659](https://github.com/Syynth/brink/pull/659))
- *(syntax,ir,analyzer)* TM-4b structs grammar + HIR + analyzer, diagnostics-only ([#665](https://github.com/Syynth/brink/pull/665))
- *(analyzer,db)* FG-3 — decompose analysis_query into narrow cutoff-friendly projections ([#632](https://github.com/Syynth/brink/pull/632))
- *(analyzer,db)* TM-3 — types = strict policy, Unknown/Conflicted-escape, E063 wiring ([#619](https://github.com/Syynth/brink/pull/619))
- *(analyzer,db)* FG-2.1 — lazy per-reference globals + full dependency narrowing ([#638](https://github.com/Syynth/brink/pull/638))
- *(syntax,analyzer)* CONST declarations accept type annotations ([#641](https://github.com/Syynth/brink/pull/641))
- *(syntax)* TM-2 inline type annotation syntax — grammar/HIR/fmt/IDE, feeding signature() ([#618](https://github.com/Syynth/brink/pull/618))
- *(analyzer,db)* FG-2 — per-def/per-SCC inference decomposition ([#631](https://github.com/Syynth/brink/pull/631))
- *(analyzer)* TM-1 checker substrate — inference queries, mono-HM per SCC ([#617](https://github.com/Syynth/brink/pull/617))
- *(compiler,runtime)* T1b-3 — stdlib slice 1: len/keys/values/contains + push/insert/remove ([#571](https://github.com/Syynth/brink/pull/571))
- *(compiler,runtime)* T1b-2 — blocks, loops, collections, indexing go live ([#570](https://github.com/Syynth/brink/pull/570))
- *(compiler)* T1b-1 superset grammar + HIR + dialect gate ([#569](https://github.com/Syynth/brink/pull/569))

### Fixed

- *(analyzer)* teach ufcs::resolve to walk decl-default lambda bodies
- *(analyzer)* check locals before globals at call sites (#2083 review)
- *(analyzer)* resolve a fn-valued CONST global's call site ([#2083](https://github.com/Syynth/brink/pull/2083))
- *(brink-analyzer)* frame-scope temp shape/reassignment tracking, fold ref-out rebinds in, stop redeclaration from erasing reassignment history
- *(brink-analyzer)* resolve an unannotated ~ temp's shape from its initializer for E063/E185 ([#2906](https://github.com/Syynth/brink/pull/2906))
- *(analyzer)* gate bare list-item lookup to #fn literal sites, not call sites
- *(analyzer)* resolve bare list items in RefKind::Function refs ([#2830](https://github.com/Syynth/brink/pull/2830))
- *(brink-analyzer)* off-db conventions confinement drops files absent from modules
- *(brink-analyzer,brink-ide,brink-lsp)* off-db conventions confinement (E169)
- *(brink-web,brink-analyzer,brink-ide)* address #2327 review findings on is_all_native reachability and docs
- *(brink-analyzer,brink-ir,brink-db)* exempt conventions injection from M-2 gate (#2297 review)
- *(brink-analyzer)* correct remaining bare-access over-reads (#2296 review)
- *(brink-ir,brink-analyzer)* module-qualified divert resolution ([#2287](https://github.com/Syynth/brink/pull/2287))
- *(brink-analyzer)* repair main — is_std_shadowed_name still called the pre-#2251 name
- *(brink-syntax,brink-analyzer,brink-ir,brink-ide)* address PR #2271 review findings
- *(brink-ir,brink-analyzer)* register RefKind::Type for field/TM-2/temp annotations ([#2249](https://github.com/Syynth/brink/pull/2249))
- *(brink-ir,brink-db,brink-analyzer)* address #2266 review findings
- *(brink-analyzer)* route ShapeTable::resolve through lookup_by_name, not a bolt-on std gate
- *(brink-analyzer)* resolve referrer_module by file, not the def's own id (#2252 review)
- *(brink-analyzer)* thread a referrer-module hint into lookup_unique_by_name
- *(brink-db)* std:: mounts as a PEER ROOT of story::, not a child of it ([#2245](https://github.com/Syynth/brink/pull/2245))
- *(brink-analyzer)* correct #2216 review findings on reachability + doc inversions
- *(brink-analyzer)* unify lookup_unique_by_name with the std-invisibility gate ([#2216](https://github.com/Syynth/brink/pull/2216))
- *(brink-ir,brink-analyzer)* close std-mount fallback gap; fix stale docs and vacuous test (#2197 review)
- *(brink-project-config)* address PR review findings on #2180's rename sweep
- *(brink-ir)* arity-check return-redirect divert targets (E176 gap)
- *(brink-analyzer,brink-ir)* arity-check divert-with-args sites (E176)
- *(brink-analyzer)* apply review fixes for #1770's per-lambda escape frame
- *(brink-analyzer)* give lambda bodies a per-lambda strict-checked frame ([#1770](https://github.com/Syynth/brink/pull/1770))
- *(brink-ir)* stop double-prefixing a nested lambda's fallback id (#1727 review)
- *(brink-ir)* HIR mints a lifted lambda's identity, LIR consumes it ([#1727](https://github.com/Syynth/brink/pull/1727))
- *(brink-analyzer,brink-db)* apply PR #2107 review fixes for #1921
- *(brink-analyzer)* a UFCS call into an EXTERNAL is now argument-checked on the db-backed path ([#1921](https://github.com/Syynth/brink/pull/1921))
- *(brink-analyzer,brink-compiler)* apply review fixes for #2085/#1769
- *(brink-analyzer)* review fixes for #1840 Q4 registration slice
- *(brink-analyzer)* register writes the conventions registry cell (#1840 Q4)
- *(brink-analyzer,brink-db)* apply PR #2082 review findings for #1840 Q5
- *(brink-ir,brink-analyzer)* apply PR #2081 review findings for #1720
- *(brink-analyzer)* apply PR #2076 review findings for #1874
- *(brink-syntax-native)* value-carrying return <expr> at prose-body position ([#1973](https://github.com/Syynth/brink/pull/1973))
- *(brink-analyzer)* correct lambda param annotation widening + coverage + dedup (#1994 review)
- *(brink-analyzer)* check_direct_call_args reaches root_content facts (#2001 review)
- *(brink-analyzer)* #fn(target, args…) checks ref-bound arguments invariantly
- *(brink-analyzer)* apply review findings on #1995 ref-invariance fix
- *(brink-analyzer)* check ref parameter arguments invariantly ([#1995](https://github.com/Syynth/brink/pull/1995))
- *(brink-analyzer,brink-db)* apply review findings to #1942 handle-producer fixtures
- *(brink-analyzer)* guard native fn-value shadow check against bare-name list items ([#1901](https://github.com/Syynth/brink/pull/1901))
- *(brink-analyzer)* exclude body-rebound param names from #1941's lambda annotation seed
- *(brink-analyzer)* a lambda's value-position read of an annotated param exports its declared type ([#1941](https://github.com/Syynth/brink/pull/1941))
- *(brink-analyzer)* review fixes for #1900 dotted-field type check
- *(brink-analyzer)* merge #1928 onto main + apply review fixes for #1910
- *(brink-analyzer)* apply string-numeric display-concat carve-out to `+=` too
- *(brink-analyzer)* string + int/float display-concat no longer reports E066 ([#1911](https://github.com/Syynth/brink/pull/1911))
- *(brink-analyzer)* resolve review findings on #1877's typed-assign checks
- *(brink-analyzer)* type native bare-name fn values in decl-initializer position ([#1895](https://github.com/Syynth/brink/pull/1895))
- *(brink-analyzer)* review fixes for #1864 direct-call arg-type PR
- *(brink-analyzer)* native fn-value E080 check must walk decl initializers too
- address review findings on #1790 frame-scoped InferPass guard
- *(analyzer)* correct #1789 review findings — no-silence claim + third direction
- *(analyzer)* infer a block-bodied lambda's tail inside its own frame
- *(analyzer)* stop silently dropping markup diagnostics in choice display slots
- *(analyzer)* drop the unreachable tag descent in markup_check
- *(review)* correct #1764 reachability overclaim + add E083/E106 regression test
- *(brink-analyzer)* correct test comment + add Option/Weighted erasure coverage (#1758 review)
- *(brink-analyzer)* address review findings on #1763 doc PR
- *(brink-analyzer)* correct false soundness claim in declared_fn_type's comment
- *(effects-spec)* address review findings on the #1735 aliasing addendum
- *(brink-analyzer)* infer_lambda no longer leaks a lambda's own frame into the enclosing def (review findings on #1750)
- *(brink-analyzer)* infer_lambda absorbs a block-bodied lambda's stmts, not just its tail
- *(brink-analyzer)* make the conservative-total gate instantiation-aware for holed callees
- *(brink-analyzer)* set new Knot annotation fields in validate.rs test fixtures ([#1719](https://github.com/Syynth/brink/pull/1719))
- *(brink-ir,brink-analyzer,brink-db)* PR #1713 review findings for #1680 gap doc
- *(compiler,analyzer,runtime,docs,wasm)* PR #1708 review findings for E157/anonymous-state ([#1674](https://github.com/Syynth/brink/pull/1674))
- *(stdlib)* review findings for PR #1707 — CI clippy fix + comparator/callback role split
- *(compiler)* frame-local projection receivers are legal (issue #1531)
- *(analyzer)* pin + document the E088 known-modules widening (PR #1686 review)
- *(analyzer)* address PR #1686 review findings on dual-reading use/IMPORT
- *(review)* address #1662 findings — vacuous overlay/projection guards, doc wording
- *(analyzer)* thread native-awareness through the pure analysis path ([#1358](https://github.com/Syynth/brink/pull/1358))
- *(brink-analyzer)* PR #1652 review findings — real stitch-param coverage, §4.2 doc-stamp, qualify_label citation
- *(brink-analyzer)* E124 admission check descends into Param name ranges
- *(brink-analyzer,bevy-brink)* correct review findings on #1620
- *(brink-analyzer)* keep E065/E066 escape reading the def's own body
- *(lsp,analyzer,cli,wasm)* review fixes for #1417 lint-override tier
- *(analyzer)* address review findings on import-alias precedence ([#1596](https://github.com/Syynth/brink/pull/1596))
- *(analyzer)* honor import aliases in resolution, not just E089 ([#1590](https://github.com/Syynth/brink/pull/1590))
- *(brink-analyzer)* review fixes for #1587 — stop annotation-shadowed arg_tys from seeding sibling params in stdlib intrinsics
- *(brink-analyzer)* cover fall-through stitch returns in collect_void_defs
- *(brink-ide+brink-db+brink-analyzer)* address review findings on PR #1584 ([#530](https://github.com/Syynth/brink/pull/530))
- *(brink-db+brink-analyzer+brink-ide)* serve Param/Temp signatures via a per-file locals path ([#530](https://github.com/Syynth/brink/pull/530))
- *(analyzer)* review findings on E151 — real control-flow terminator predicate + on-by-default wording (PR #1575)
- *(lsp)* unpin M-2d native-homonym diagnostics from declared dialect; fix stale prose
- *(brink-ir,brink-analyzer)* address review findings on ResolvedRef range contract PR
- *(brink-analyzer)* restore void-annotation guard on return-escape check (PR #1556 review)
- *(brink-analyzer)* E065/E066 return-escape check extends past is_function (E150)
- *(review)* correct #1540 review-blocking issues on PR #1548
- *(brink-analyzer,brink-syntax)* review findings for #1509 stitch return-type
- *(brink-analyzer,brink-runtime)* review findings for #1542 coverage bundle
- *(brink-analyzer)* allow clippy::panic in coalesce test module
- *(review)* address PR #1536 review findings
- review findings for PR #1516 (coalesce RuntimeCheck reachability + doc gate)
- *(review)* merge main into B1b as-binding + apply reviewer findings ([#1475](https://github.com/Syynth/brink/pull/1475))
- *(analyzer)* UFCS review fixes — prelude fallback, cross-file receiver typing, Ty::display(), free-fn arity check ([#1482](https://github.com/Syynth/brink/pull/1482))
- *(analyzer)* fence the UFCS callee fallback to real call sites ([#1482](https://github.com/Syynth/brink/pull/1482))
- *(analyzer)* surface coalescing mismatches as E066, fix eager-eval and precedence gaps (#1469 review)
- *(brink-analyzer)* re-export iterate_val_ty (review finding)
- *(review)* correct stale merge-semantics docs + strengthen reapply test ([#1397](https://github.com/Syynth/brink/pull/1397))
- *(brink-analyzer)* apply_project_config replaces the [lints] policy, not merge
- *(brink-analyzer)* validate [lints] codes against the real DiagnosticCode set
- *(brink-analyzer)* exclude Param from value-call local narrowing (soundness)
- *(analyzer,ide)* semantic-type honesty for unregistered host types ([#1027](https://github.com/Syynth/brink/pull/1027))
- *(compile)* feed manifest external signatures to the compile-path strict pass (Closes #1004)
- *(brink-analyzer)* E105 await-purity recurses into struct-literal fields
- *(brink-analyzer)* record write atoms for T1b stdlib mutators + indexed-assignment targets ([#880](https://github.com/Syynth/brink/pull/880))
- *(brink-analyzer)* T2-1 effect rows write through ref params at the call site
- *(brink-analyzer)* update test helper for resolve() ImportScope param
- *(brink-analyzer)* ImportScope matches import_covers' (module,name) granularity
- *(analyzer)* E087 false positive on single-file declared-module self-reference ([#795](https://github.com/Syynth/brink/pull/795))
- *(compiler)* thread manifest handle-kind vocabulary into inference ([#774](https://github.com/Syynth/brink/pull/774))
- *(analyzer)* derive per-file module for symbol-less files; narrow E088 doc
- *(analyzer)* call()/bind() intrinsics statically check under strict mode ([#733](https://github.com/Syynth/brink/pull/733))
- *(analyzer)* declaration-derived signatures carry Ty::Fn for global VARs ([#712](https://github.com/Syynth/brink/pull/712))
- *(analyzer,db)* E063 error-severity under strict + void-assignment error E067 ([#619](https://github.com/Syynth/brink/pull/619))
- *(analyzer)* apply TM-2 review rulings — E063 opt-in ratified, strict-ink suppresses E061/E062 ([#618](https://github.com/Syynth/brink/pull/618))

### Other

- Merge branch 'main' into auto/issue-2298
- Review-fix round for #2298: honest hint wording, pinned Constant shadow order, clean fixtures
- Fix #2298: close the module-qualified-import remainder #2287/#2296 left
- Address review findings: rustfmt, E188.md suppression channels, verbatim quotations
- ConventionsProjection carries !name dispatch handler rows ([#2352](https://github.com/Syynth/brink/pull/2352))
- Address review findings: call-through phrasing for FieldCall arg mismatches, pin index convention in test, E063.md producer list
- Check argument types/arity for UFCS field calls (issue #1918)
- fix coalesce misattribution; pin const-valued receiver in decl lambda (#2096 review)
- cargo fmt for #2083's analyzer fix and its new tests
- Rework #2320 per adversarial review: fix at the pointer's read site, not root_relative_key
- Fix #2320: resolve relative [project] conventions pointer against native_root, not cwd
- Fix E185 review findings: unresolved-RHS blind spot, spec drift, off-db test
- Add E185: unknown struct field on a plain assignment target ([#1944](https://github.com/Syynth/brink/pull/1944))
- Apply PR #2871 review findings: inverted comment, E035.md spec drift, dedupe test
- *(analyzer)* pin locals-as-reserved-builtin-call-site gap (issue #2867)
- Apply #2866 review findings: missed builtin-hover copy, self-testing mutator test, stale docs
- unify reserved builtin/stdlib name lists into one canonical source
- Fix PR #2859 review findings: call-site guard, manifest-aware proptest filter, spec drift
- Fix silent drop: author-declared symbols now shadow built-in names
- *(analyzer)* pin proptest completeness counterexample (issue #2830)
- Merge branch 'main' into auto/issue-2793
- pin actual E063 fallout for #2793's coalesce/contains findings
- audit BodyTypes::locals consumers for #2786 annotated-param visibility ([#2793](https://github.com/Syynth/brink/pull/2793))
- Merge remote-tracking branch 'origin/main' into HEAD
- Pin the two non-diagnostic behavior changes and the untested consumers ([#2773](https://github.com/Syynth/brink/pull/2773))
- Apply review findings: spec-doc the CHECK-side lambda-frame rule, cover the expr-body path, collapse the six-way pruned_locals_for_lambda copy-paste
- Fix bare-name-keyed locals shadowing hazard for lambda-descending analyzer walkers
- fix fn-param re-bind hazard in E116 annotation overlay; doc drift
- an annotated `: Option<T>` param now reaches E116 ([#2782](https://github.com/Syynth/brink/pull/2782))
- fix E116 review findings — exhaustiveness, dedup, root-content global test
- E116 Option-condition walk now visits hir.root_content
- fix E116 lambda-body false positives + close switch-descent gap
- E116 Option-condition walk now descends into lambda block bodies
- Merge branch 'main' into auto/issue-1829
- distinguishability tests for per-attribute E165 ranging + changeset
- give SpanAttr per-attribute provenance so E165 doesn't collapse
- guard unify's pair-match wildcard against future nesting Ty variants
- *(brink-analyzer)* share STORY_ROOT constant in duplicated native_module_path
- *(brink-analyzer)* hoist per-check maps in no_world_reads BFS; document two gaps
- Merge remote-tracking branch 'origin/main' into train-fix
- Merge pull request #2254 from Syynth/auto/issue-2217
- *(brink-ir,brink-analyzer,brink-db)* generalize STD_ROOT/is_std_module to a set of reserved mount roots ([#2251](https://github.com/Syynth/brink/pull/2251))
- Merge remote-tracking branch 'origin/main' into auto/issue-2108
- checkpoint before merging origin/main (issue #2108)
- Merge remote-tracking branch 'origin/main' into train-fix
- Merge remote-tracking branch 'origin/main' into train-fix
- rename [project] elements to [project] conventions with deprecated alias ([#2180](https://github.com/Syynth/brink/pull/2180))
- *(brink-analyzer)* update stale #2080 not-yet-mounted notes
- Merge remote-tracking branch 'origin/main' into train-fix
- *(brink-analyzer)* pin the Stitch arm of check_divert_arity's kind guard
- Merge remote-tracking branch 'origin/main' into train-fix
- *(brink-analyzer)* fix stale hand-walk prose after #2098 visitor migration
- *(brink-analyzer)* migrate 6 decl-initializer walks onto HirVisitor
- Merge remote-tracking branch 'origin/main' into train-fix
- Merge origin/main into train-fix for PR #2110
- Merge remote-tracking branch 'origin/main' into train-fix
- Merge pull request #2095 from Syynth/auto/issue-1840-registration
- *(brink-analyzer)* correct coalesce.rs prose #1774 falsifies (review finding)
- Merge origin/main into train-fix
- Merge origin/main into auto/issue-1994
- Merge remote-tracking branch 'origin/main' into train-fix
- *(brink-analyzer)* document #fn as a second DirectCallArgMismatch producer (#2001 review)
- *(brink-analyzer)* fix infer_fn_literal comment contradicting its own code (#2001 review)
- *(analyzer,brink-db)* replace opaque_handle scaffolding with registered handle producers ([#1942](https://github.com/Syynth/brink/pull/1942))
- *(brink-analyzer)* fix stale #fn-only prose after native bare-name E119 support
- Merge remote-tracking branch 'origin/main' into train-fix
- *(brink-analyzer)* close #1901 empirically — cross-file shadow can never legitimately compile
- Merge pull request #1937 from Syynth/auto/issue-1903
- Merge pull request #1946 from Syynth/auto/issue-1919
- Merge remote-tracking branch 'origin/main' into train-fix
- *(brink-analyzer)* check plain struct-field assignment (~ p.x = expr) against declared field type ([#1900](https://github.com/Syynth/brink/pull/1900))
- *(brink-analyzer)* document the FieldCall call-edge over-approximation
- Merge origin/main into train-fix
- *(brink-analyzer)* check UFCS-desugared call argument types ([#1881](https://github.com/Syynth/brink/pull/1881))
- Merge remote-tracking branch 'origin/main' into train-fix
- *(t1c-spec)* qualify the fn-value typing/lowering agreement claim
- Merge pull request #1886 from Syynth/auto/issue-1876
- *(brink-ir/brink-analyzer)* project-level injection point for an evaluated conventions registry ([#1863](https://github.com/Syynth/brink/pull/1863)) ([#1888](https://github.com/Syynth/brink/pull/1888))
- Merge remote-tracking branch 'origin/main' into train-fix
- Merge remote-tracking branch 'origin/main' into train-fix
- cargo fmt conventions_confinement.rs and analysis.rs ([#1844](https://github.com/Syynth/brink/pull/1844))
- *(brink-ir/brink-analyzer/brink-db)* confine pattern-claiming handlers to the brink.toml-named conventions module ([#1844](https://github.com/Syynth/brink/pull/1844))
- *(brink-ir)* natural-notation @[element(claims)] dispatch, E166, docs, changeset ([#1838](https://github.com/Syynth/brink/pull/1838))
- *(brink-ir)* natural-notation @[element(claims)] handlers dispatch prose lines ([#1838](https://github.com/Syynth/brink/pull/1838))
- Merge remote-tracking branch 'origin/main' into train-pr
- give SpanPart per-span provenance so E164/E165 don't collapse ([#1782](https://github.com/Syynth/brink/pull/1782))
- *(#1808)* repoint dangling #1680 tracker refs, fix same-file contradiction
- Merge remote-tracking branch 'origin/main' into train-fix
- regression guard for frame-scoped InferPass fields (issue #1790)
- cargo fmt
- Merge origin/main into auto/issue-1779
- Merge remote-tracking branch 'origin/main' into train-fix
- merge origin/main into train-fix for review fixes
- Merge origin/main into train-fix for PR #1767
- *(brink-analyzer)* document why collect_temps skips Expr::Lambda ([#1763](https://github.com/Syynth/brink/pull/1763))
- name the Ty::Unknown poisoning exception on FnRow's doc + changeset
- *(brink-analyzer)* fix wrong diagnostic code in assignable's doc comment
- origin/main into train-fix for PR #1754
- Merge remote-tracking branch 'origin/main' into train-fix
- *(brink-analyzer)* drop the false "classifies to a creation site" claim on call_fn_args
- Merge remote-tracking branch 'origin/main' into train-fix
- Merge origin/main into train-fix
- *(brink-db)* pin the lambda effect-row gap blocking #1680
- Merge remote-tracking branch 'origin/main' into train-fix
- Merge remote-tracking branch 'origin/main' into train-fix
- Merge remote-tracking branch 'origin/main' into auto/issue-1685
- Merge remote-tracking branch 'origin/main' into auto/issue-1436
- merge origin/main + address review findings on #1615
- Merge remote-tracking branch 'origin/main' into auto/issue-1591
- Merge remote-tracking branch 'origin/main' into train-fix
- Merge origin/main into train-fix for PR #1585
- Merge remote-tracking branch 'origin/main' into train-fix
- Merge origin/main into train-fix for PR #1579
- *(analyzer)* native asymmetric choice-branch dead-end (E151, issue #1219)
- *(brink-ir,brink-analyzer)* pin the call-path ResolvedRef range contract ([#1561](https://github.com/Syynth/brink/pull/1561))
- cargo fmt
- Merge pull request #1547 from Syynth/auto/issue-1526
- Merge remote-tracking branch 'origin/main' into train-fix
- Merge origin/main into train-fix
- Merge remote-tracking branch 'origin/main' into train-fix
- *(brink-analyzer,brink-runtime)* prop_oneof! exhaustiveness sweep for RefKind/MapKey
- Merge remote-tracking branch 'origin/main' into train-fix
- Merge origin/main into train-fix
- update stale UFCS wiring prose now that brink-ide reads the table
- Merge remote-tracking branch 'origin/main' into train-fix
- Merge remote-tracking branch 'origin/main' into train-fix
- Merge remote-tracking branch 'origin/main' into train-fix
- Merge remote-tracking branch 'origin/main' into train-fix
- Merge remote-tracking branch 'origin/main' into train-fix
- merge main + address review: wire E084/E106 to native surface, name E138's key
- Merge remote-tracking branch 'origin/main' into train-fix
- Merge remote-tracking branch 'origin/main' into train-pr
- invert the brink-project-config → brink-analyzer edge ([#1234](https://github.com/Syynth/brink/pull/1234))
- add `tail` to the shared HIR Block (expand phase) ([#1216](https://github.com/Syynth/brink/pull/1216))
- B0.4 step 1: additive doc/visibility/was HIR fields (declaration nodes)
- corpus-wide admission-clean gate + NF-6 perf budget; fix O(n^2)
- one malformed-fixture test per admission E-code (#672-A posture)
- the HIR admission validator, wired at the lowered_query seam
- explicit Return.kind — ReturnKind replaces ptr-presence semantics (Q7a, D5/F-I#6)
- Merge pull request #1156 from Syynth/auto/ns-a7
- analyzer wiring — Ty::Weighted, typing arms, effect rows, F29 discharge
- F29(a) refined-faults carve-out + end-to-end ordering tests
- sort family in LIR/codegen/analyzer + E119 comparator-contract gate
- Merge origin/main (post-#1133) — E116+E117 coexist; A5 rows absorbed into the shared intrinsics table
- Merge origin/main (NS-A3 registry) into ns-a6
- Merge remote-tracking branch 'origin/main' into train-pr
- E078 classifies variable/call/index-valued int()/float() arguments ([#983](https://github.com/Syynth/brink/pull/983))
- Merge pull request #1015 from Syynth/auto/issue-994
- *(analyzer)* cover E071 stitch-scope dispatch + order-independence ([#670](https://github.com/Syynth/brink/pull/670))
- Merge origin/main into train-fix for PR #975
- E071 classifies variable/call/index-valued struct field initializers ([#670](https://github.com/Syynth/brink/pull/670))
- expose structs::declared_shapes/ShapeInfo as a public API ([#858](https://github.com/Syynth/brink/pull/858))
- Merge pull request #951 from Syynth/auto/issue-598
- merge origin/main into train-fix
- *(brink-analyzer)* unify order-independence law, incl. Conflicted absorption ([#746](https://github.com/Syynth/brink/pull/746))
- fmt, E052 fence doc, changeset, and exhaustive-match completion for await
- Merge remote-tracking branch 'origin/main' into train-pr
- Merge origin/main into train-fix
- Merge branch 'main' into auto/issue-801
- Merge remote-tracking branch 'origin/main' into train-pr
- Merge branch 'main' into auto/issue-784
- Merge pull request #800 from Syynth/fix/795-e087-self-reference
- Merge remote-tracking branch 'origin/main' into train-pr
- origin/main into feat/750-fg3-analysis-query-split — re-apply FG-3 completion onto the queries/ split
- origin/main into train-fix for PR #770
- M-2 clippy/fmt polish + @brink-lang/web changeset
- Merge pull request #749 from Syynth/auto/issue-733
- complete the E075->E078 renumber ([#659](https://github.com/Syynth/brink/pull/659))
- Merge remote-tracking branch 'origin/main' into auto/issue-641
- Merge remote-tracking branch 'origin/main' into auto/issue-641
- sweep converter mentions after pipeline retirement ([#544](https://github.com/Syynth/brink/pull/544))
- setSemanticTypeDiagnosticSeverity lever ([#532](https://github.com/Syynth/brink/pull/532))
- Merge remote-tracking branch 'origin/main' into train-pr
- split locals out of symbol_index (post-slice-B cutoff tightening)
- salsa into brink-db — query-memoized pipeline stages (phase 0 slice B) ([#515](https://github.com/Syynth/brink/pull/515))
- extract the symbol service from brink-analyzer (phase 0 slice A) ([#509](https://github.com/Syynth/brink/pull/509))

## [0.0.11](https://github.com/Syynth/brink/compare/brink-analyzer-v0.0.10...brink-analyzer-v0.0.11) - 2026-07-11

### Other

- Merge pull request #495 from Syynth/bronch/compiler-local-var-keyword-0fdbbc
- is_local on test Knot fixtures ([#473](https://github.com/Syynth/brink/pull/473))

## [0.0.10](https://github.com/Syynth/brink/compare/brink-analyzer-v0.0.9...brink-analyzer-v0.0.10) - 2026-07-10

### Other

- Story::new takes Arc<Program>, not &Program
- shared read-only HIR visitor + migrate 4 walkers ([#457](https://github.com/Syynth/brink/pull/457)) ([#464](https://github.com/Syynth/brink/pull/464))

## [0.0.7](https://github.com/Syynth/brink/compare/brink-analyzer-v0.0.6...brink-analyzer-v0.0.7) - 2026-06-20

### Other

- welcoming README (playground/book links, overview, LLM-experiment disclaimer) ([#285](https://github.com/Syynth/brink/pull/285))

## [0.0.6](https://github.com/Syynth/brink/compare/brink-analyzer-v0.0.5...brink-analyzer-v0.0.6) - 2026-06-19

### Added

- *(studio)* host functions panel categories + search ([#210](https://github.com/Syynth/brink/pull/210)) ([#270](https://github.com/Syynth/brink/pull/270))

## [0.0.5](https://github.com/Syynth/brink/compare/brink-analyzer-v0.0.4...brink-analyzer-v0.0.5) - 2026-06-17

### Added

- *(studio)* argument widgets stage 5 — arg-groups + inter-arg context + modal ([#222](https://github.com/Syynth/brink/pull/222))
- *(studio)* argument widgets stage 2 — argument_widgets query + Fill ([#219](https://github.com/Syynth/brink/pull/219))

## [0.0.4](https://github.com/Syynth/brink/compare/brink-analyzer-v0.0.3...brink-analyzer-v0.0.4) - 2026-06-15

### Added

- *(manifest,ide)* static value-source + value-label inlay hints ([#174](https://github.com/Syynth/brink/pull/174)) ([#203](https://github.com/Syynth/brink/pull/203))

### Fixed

- *(#187)* tunnel calls aren't terminal (E033) + resolve diagnostics to paths (#190)

## [0.0.3](https://github.com/Syynth/brink/compare/brink-analyzer-v0.0.2...brink-analyzer-v0.0.3) - 2026-06-13

### Added

- host capability manifest — Tier 1 + closed Tier 2 (Track B MVP) ([#74](https://github.com/Syynth/brink/pull/74))

### Other

- Studio IDE: doc comments + type hints for all declarations (Track B integration) ([#101](https://github.com/Syynth/brink/pull/101))
