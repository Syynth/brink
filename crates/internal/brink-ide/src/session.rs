//! Stateful IDE session wrapping `ProjectDb`.
//!
//! `IdeSession` is the single entry point for IDE queries in the wasm
//! bridge. It owns the project database; analysis is the db's
//! `analysis_query` (option A, ruled 2026-08-24 — see
//! `docs/live-typing-diagnostics-divergence.md`), so a keystroke pays one
//! incremental salsa pull instead of the retired snapshot-clone +
//! whole-project off-db re-analysis.

use std::collections::BTreeMap;
use std::sync::Arc;

use brink_analyzer::{AnalysisResult, ExternalCheckSeverity, SemanticTypeDiagnosticSeverity};
use brink_db::{AnalysisOptions, Dialect, LintLevel, LintPolicy, TypePolicy};
use brink_db::{CompileProduct, ProjectDb};
use brink_environment::{ManifestSource, OptionOverrides};
use brink_ir::{FileId, HirFile, HostManifest, ResolvedDialect, SymbolManifest};

use crate::hir_projection::Projection;

/// Why [`IdeSession::compile`] could not produce an artifact for the requested
/// entry point. Diagnostics that merely *prevent* a successful compile (parse,
/// lowering, analysis errors) are carried in [`CompileProduct::errors`], not
/// here — this is only the "there is nothing to compile" precondition.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CompileEntryError {
    /// The requested entry path is not a file loaded in this session.
    #[error("entry file not found in session: {0}")]
    EntryNotFound(String),
}

/// Stateful IDE session — owns `ProjectDb`; analysis is the db's own
/// memoized `analysis_query` (option A, ruled 2026-08-24 — no session-side
/// cache, no off-db snapshot road).
pub struct IdeSession {
    db: ProjectDb,
    /// `[project] drafts` globs, as the author wrote them. Session state
    /// rather than analysis input: drafts are a *reporting* concept
    /// (`crate::drafts`), and changing them needs no re-analyze.
    draft_globs: Vec<String>,
    /// What the last applied `brink.toml` resolved to
    /// (`crate::project_settings`).
    pub(crate) settings: crate::project_settings::ProjectSettings,
    /// The settings as `brink.toml` has them, or the defaults without one.
    file_options: AnalysisOptions,
    /// What the host set itself, which wins over the file. Kept apart from it
    /// so that reading the file again starts over from the defaults (#3939).
    overrides: OptionOverrides,
    /// The two together: what the project is analyzed with.
    options: AnalysisOptions,
    /// Host-pushed values for `host`-source semantic types (Tier 3, #174).
    /// Query-time only — not part of analysis, so a push needs no re-analyze.
    host_values: crate::HostValues,
    /// Severity policy for manifest-driven external checks.
    external_check: ExternalCheckSeverity,
    /// Severity policy for unknown-semantic-type diagnostics (`E040`),
    /// parallel to `external_check` (#532).
    semantic_type_check: SemanticTypeDiagnosticSeverity,
    /// The registered dialogue dialect (#368), pre-compiled for
    /// classification. Tooling-only, query-time state consumed by
    /// `line_contexts` — never part of analysis, so registering one needs no
    /// re-analyze. `None` means no dialect is mounted (plain structural
    /// classification only).
    dialect: Option<ResolvedDialect>,
}

impl IdeSession {
    /// Create an empty session.
    pub fn new() -> Self {
        // Stories compiled here can be debugged unless the host turns it off
        // (decision log, "debug info on by default"). A release export has no
        // debug info.
        let overrides = OptionOverrides {
            debug_info: true,
            ..OptionOverrides::default()
        };
        let options = AnalysisOptions {
            emit_debug_info: true,
            ..AnalysisOptions::default()
        };
        Self {
            db: ProjectDb::new(),
            draft_globs: Vec::new(),
            settings: crate::project_settings::ProjectSettings::default(),
            file_options: AnalysisOptions::default(),
            overrides,
            options,
            host_values: crate::HostValues::new(),
            external_check: ExternalCheckSeverity::default(),
            semantic_type_check: SemanticTypeDiagnosticSeverity::default(),
            dialect: None,
        }
    }

    /// A session of its own with `db`'s files, options, entry and module roots,
    /// so that it finds the same diagnostics.
    #[must_use]
    pub fn copy_of(db: &ProjectDb) -> Self {
        let mut copy = Self::new();
        for file in db.file_ids() {
            if let (Some(path), Some(source)) = (db.file_path(file), db.source(file)) {
                copy.db.set_file(path, source.to_owned());
            }
        }
        copy.db.set_native_root(db.native_root().map(str::to_owned));
        copy.db.set_ink_root(db.ink_root().map(str::to_owned));
        if let Some(entry) = db.entry().and_then(|entry| db.file_path(entry)) {
            copy.db.set_entry(entry);
        }
        copy.set_analysis_options(db.analysis_options().clone());
        copy.refresh_analysis();
        copy
    }

    /// Whether `id` is a mounted stdlib file rather than the author's own. It
    /// is never their draft, and never theirs to edit, rename or delete.
    #[must_use]
    pub fn is_mounted_std(&self, id: FileId) -> bool {
        self.db.is_library_file(id)
    }

    /// Every mounted stdlib file, in id order.
    pub fn mounted_std_ids(&self) -> impl Iterator<Item = FileId> + '_ {
        self.db.library_file_ids()
    }

    /// See [`ProjectDb::set_library`].
    pub fn set_library(&mut self, files: Vec<(String, String)>) {
        self.db.set_library(files);
    }

    /// `[project] drafts` globs (`crate::drafts`).
    pub fn set_draft_globs(&mut self, globs: Vec<String>) {
        self.draft_globs = globs;
    }

    /// The configured draft globs, as authored.
    #[must_use]
    pub fn draft_globs(&self) -> &[String] {
        &self.draft_globs
    }

    /// Use the settings `brink.toml` has, under whatever the host set itself.
    /// Returns a warning for each of the host's that has no effect.
    pub(crate) fn set_file_options(&mut self, options: AnalysisOptions) -> Vec<String> {
        self.file_options = options;
        self.update_options()
    }

    /// Use exactly `options`, which were worked out elsewhere, and forget any
    /// the host set here before.
    pub fn set_analysis_options(&mut self, options: AnalysisOptions) {
        self.external_check = options.external_check;
        self.semantic_type_check = options.semantic_type_check;
        self.overrides = OptionOverrides {
            debug_info: options.emit_debug_info,
            ..OptionOverrides::default()
        };
        self.file_options = options;
        self.update_options();
    }

    /// Put the file's settings and the host's together, and analyze with them.
    fn update_options(&mut self) -> Vec<String> {
        let mut options = self.file_options.clone();
        let warnings = self.overrides.apply_to(&mut options);
        options.external_check = self.external_check;
        options.semantic_type_check = self.semantic_type_check;
        self.options = options;
        self.reanalyze();
        warnings.into_iter().map(|warning| warning.0).collect()
    }

    /// Register (or replace) the host-capability manifest and re-analyze. It
    /// wins over the one `brink.toml` names (decision log 2026-10-09).
    pub fn set_host_manifest(&mut self, manifest: HostManifest) {
        self.overrides.host_manifest = ManifestSource::Registered(manifest);
        self.update_options();
    }

    /// Clear the registered host manifest and re-analyze. The one `brink.toml`
    /// names, if any, is used again.
    pub fn clear_host_manifest(&mut self) {
        self.overrides.host_manifest = ManifestSource::FromConfig;
        self.update_options();
    }

    /// Replace the host-pushed value cache (Tier 3, #174). No re-analyze — these
    /// values are consumed only by the argument picker + value-label inlay
    /// hints at query time, not by analysis.
    pub fn set_host_values(&mut self, values: crate::HostValues) {
        self.host_values = values;
    }

    /// Clear the host-pushed value cache.
    pub fn clear_host_values(&mut self) {
        self.host_values.clear();
    }

    /// The host-pushed value cache (empty when no host is attached).
    #[must_use]
    pub fn host_values(&self) -> &crate::HostValues {
        &self.host_values
    }

    /// Register (or replace) the dialogue dialect (#368). Compiles the
    /// dialect's patterns once, up front, so `line_contexts` never
    /// re-compiles on a hot path. Tooling-only — consumed at query time by
    /// `line_contexts`, never by analysis, so no re-analyze.
    ///
    /// Prefer [`set_dialect_config`](Self::set_dialect_config): it also
    /// writes the db's dialect input (#3064 B1), which the per-segment
    /// editor queries read as a tracked dependency. This compiled-form
    /// setter remains for callers that never touch those queries.
    pub fn set_dialect(&mut self, dialect: ResolvedDialect) {
        self.dialect = Some(dialect);
    }

    /// Register (or replace) the dialect from its pure-JSON config —
    /// compiles once here AND writes the db input (guarded against
    /// no-op rewrites: salsa's setter stamps the revision
    /// unconditionally, the same hazard `sync_db_options` guards).
    pub fn set_dialect_config(&mut self, config: brink_ir::DialogueDialect) {
        if let Ok(resolved) = ResolvedDialect::compile(&config) {
            self.dialect = Some(resolved);
        }
        if self.db.dialect_config() != Some(&config) {
            self.db.set_dialect(Some(config));
        }
    }

    /// Clear the registered dialect. `line_contexts` reverts to plain
    /// structural classification (no `dialect` facet on any line).
    pub fn clear_dialect(&mut self) {
        self.dialect = None;
        if self.db.dialect_config().is_some() {
            self.db.set_dialect(None);
        }
    }

    /// The registered dialect, if any.
    #[must_use]
    pub fn dialect(&self) -> Option<&ResolvedDialect> {
        self.dialect.as_ref()
    }

    /// Set the dialect of the project's `.ink` files, whatever `brink.toml`
    /// says, and re-analyze.
    pub fn set_language_dialect(&mut self, dialect: Dialect) {
        self.overrides.dialect = Some(dialect);
        self.update_options();
    }

    /// The dialect of the project's `.ink` files.
    #[must_use]
    pub fn language_dialect(&self) -> Dialect {
        self.options.dialect
    }

    /// Set the type checking of the project's `.ink` files, whatever
    /// `brink.toml` says, and re-analyze. `Strict` in a strict ink project is
    /// a settings error (`E064`).
    pub fn set_type_policy(&mut self, types: TypePolicy) {
        self.overrides.types = Some(types);
        self.update_options();
    }

    /// The type checking in effect: what was set, or else the dialect's
    /// default (#1127).
    #[must_use]
    pub fn type_policy(&self) -> TypePolicy {
        self.options.type_policy()
    }

    /// Set the severities the host chose itself, in place of any it chose
    /// before, and re-analyze. They win over `[lints]` in `brink.toml`.
    /// Returns a warning for each code that can't be changed.
    pub fn set_lint_overrides(&mut self, lints: BTreeMap<String, LintLevel>) -> Vec<String> {
        self.overrides.lints = lints;
        self.update_options()
    }

    /// Set whether warnings are errors, whatever `brink.toml` says, or with
    /// `None` leave it to `brink.toml`. Re-analyzes.
    pub fn set_deny_warnings(&mut self, deny_warnings: Option<bool>) {
        self.overrides.deny_warnings = deny_warnings;
        self.update_options();
    }

    /// The severities in effect.
    #[must_use]
    pub fn lint_policy(&self) -> &LintPolicy {
        &self.options.lints
    }

    /// Turn the D6 `DebugInfo` section on or off for **this session's**
    /// compiles (`docs/debugger-spec.md` §1.2, issue #3229).
    ///
    /// This is the toggle that makes the debugger reachable at all: D4's
    /// runtime position, D6's section, D7's locals table and D9's
    /// program→source resolver are all inert against an artifact compiled
    /// without it. A studio turns it on for the session it is about to
    /// debug and off again when that session ends, per the 2026-08-28
    /// ruling — per-session rather than always-on (which would pay the
    /// size and time cost on every keystroke of ordinary authoring) or a
    /// `brink.toml` key (which would make debuggability a property of the
    /// project, and default every existing project to off).
    ///
    /// **Not an analysis input.** Diagnostics are byte-identical either
    /// way; only what codegen emits changes. `debug_info_policy_query`'s
    /// narrow projection means an already-analyzed project re-runs
    /// `story_data_query` and nothing else — so the recompile a host pays
    /// for at debug-start is a codegen pass, not a reanalysis. Hence
    /// `sync_db_options` here and deliberately no `reanalyze()`: calling
    /// it would throw away memoized diagnostics to no effect.
    ///
    /// No-ops when the value is unchanged, so a host may call it
    /// unconditionally on every debug-session start without invalidating
    /// the compiled artifact it already has.
    pub fn set_emit_debug_info(&mut self, enabled: bool) {
        self.overrides.debug_info = enabled;
        self.options.emit_debug_info = enabled;
        self.sync_db_options();
    }

    /// Whether this session's compiles emit the `DebugInfo` section
    /// (#3229). See [`Self::set_emit_debug_info`].
    #[must_use]
    pub fn emit_debug_info(&self) -> bool {
        self.options.emit_debug_info
    }

    /// Set the severity policy for manifest-driven external checks, then
    /// re-analyze.
    pub fn set_external_check(&mut self, severity: ExternalCheckSeverity) {
        self.external_check = severity;
        self.update_options();
    }

    /// Set the severity policy for unknown-semantic-type diagnostics
    /// (`E040`), then re-analyze. Parallel to [`Self::set_external_check`]
    /// (#532) — raise to `Error` to re-enable strict checking (catching
    /// typo'd host semantic-type tags) even with no manifest registered.
    pub fn set_semantic_type_check(&mut self, severity: SemanticTypeDiagnosticSeverity) {
        self.semantic_type_check = severity;
        self.update_options();
    }

    /// Re-establish analysis freshness after an option change: push the
    /// session's options into the db (see
    /// [`sync_db_options`](Self::sync_db_options) — every option setter
    /// funnels through here) and eagerly pull the memoized analysis so the
    /// cost lands here rather than on the next query. The projection cache
    /// clear rides the options write inside `sync_db_options`.
    fn reanalyze(&mut self) {
        self.sync_db_options();
        self.db.analysis();
    }

    /// Write the session's current [`analysis_options`](Self::analysis_options)
    /// into its own [`ProjectDb`] as a salsa input (issue #1553). Since
    /// option A (2026-08-24) EVERY analysis read is a db query gated on this
    /// input — `analysis_query` included, not just the direct readers
    /// (`per_file_diagnostics`, `symbol_index`, `diagnostics`, `effects`,
    /// `infer_body`) #1553 originally closed the gap for.
    ///
    /// Guarded against unchanged values: salsa's `set_analysis_options`
    /// stamps the current revision unconditionally on every write, so an
    /// unguarded call would invalidate every reader even when the value
    /// didn't actually change. An actual write also clears the projection
    /// cache — the identity join is derived from analysis, which the write
    /// just invalidated. [`compile`](Self::compile) applies the same guard
    /// to its caller-supplied options (#2885's resolution — one db, one
    /// options input, every writer guarded).
    fn sync_db_options(&mut self) {
        if self.db.analysis_options() != &self.options {
            self.db.set_analysis_options(self.options.clone());
        }
    }

    /// Add or update a source file in the database. Projection
    /// invalidation is salsa's job since #3064 B2 — the
    /// per-segment projection memos backdate on their own, no session
    /// cache to wipe.
    pub fn update_source(&mut self, path: &str, source: String) -> FileId {
        self.db.update_file(path, source)
    }

    /// Remove a file from the project.
    pub fn remove_file(&mut self, path: &str) {
        self.db.remove_file(path);
    }

    /// The file's HIR projection — computed once per source/analysis
    /// generation and shared by every structural view (#480). Always carries
    /// the analyzer identity join (a superset the structural views simply
    /// ignore) — analysis is always available from the db since option A.
    /// The file's assembled per-line contexts (#3064 B3) — per-segment
    /// memoized on the db road; dialect-classified when a dialect config
    /// is registered via [`set_dialect_config`](Self::set_dialect_config).
    pub fn line_contexts(
        &self,
        file: FileId,
    ) -> Option<Arc<Vec<brink_source_info::line_context::LineContext>>> {
        self.db.line_contexts(file)
    }

    /// The file's assembled semantic tokens (#3064 B4) — per-segment
    /// memoized on the db road with a range-free resolution-kind seam.
    pub fn semantic_tokens(
        &self,
        file: FileId,
    ) -> Option<Arc<Vec<brink_source_info::semantic_tokens::RawToken>>> {
        self.db.semantic_tokens(file)
    }

    /// Outbound-delta manifest passthrough (#3064 option A).
    pub fn segment_manifest(&self, file: FileId) -> Option<(Vec<(String, u32)>, u32)> {
        self.db.segment_manifest(file)
    }

    /// Outbound-delta context slice passthrough (#3064 option A).
    pub fn segment_line_contexts_slice(
        &self,
        file: FileId,
        key: &str,
    ) -> Option<Vec<brink_source_info::line_context::LineContext>> {
        self.db.segment_line_contexts_slice(file, key)
    }

    /// Classifier-only token slice passthrough (#3064 micro) — never
    /// pulls index/resolve; the deferred refresh swaps in the refined
    /// slice.
    pub fn segment_semantic_tokens_slice_fast(
        &self,
        file: FileId,
        key: &str,
    ) -> Option<Vec<brink_source_info::semantic_tokens::RawToken>> {
        self.db.segment_semantic_tokens_slice_fast(file, key)
    }

    /// Outbound-delta token slice passthrough (#3064 option A).
    pub fn segment_semantic_tokens_slice(
        &self,
        file: FileId,
        key: &str,
    ) -> Option<Vec<brink_source_info::semantic_tokens::RawToken>> {
        self.db.segment_semantic_tokens_slice(file, key)
    }

    pub fn projection(&self, file: FileId) -> Option<Arc<Projection>> {
        // #3064 B2: the db's assembled per-segment projection replaces the
        // session-level wipe-on-every-edit cache — a keystroke inside one
        // knot re-walks that knot's fragment only, and salsa owns the
        // invalidation (the identity join reads `resolutions_index`, the
        // cheap FG-3 half). Byte-identity with the whole-file walk is
        // corpus-gated in `brink-db`'s `segments` tests.
        self.db.projection(file)
    }

    /// Update source and re-establish fresh analysis: write the file input,
    /// sync the session's options into the db (the #2885 gap, CLOSED here by
    /// option A — a caller whose only interaction is `update_and_analyze`
    /// now analyzes under the session's real options, no setter required),
    /// and eagerly pull the memoized analysis so the incremental cost lands
    /// at the edit rather than on the first query after it.
    pub fn update_and_analyze(&mut self, path: &str, source: String) -> FileId {
        let file_id = self.update_source(path, source);
        self.refresh_analysis();
        file_id
    }

    /// The analysis half of [`update_and_analyze`](Self::update_and_analyze):
    /// sync the session's options into the db (guarded) and eagerly pull the
    /// memoized analysis. Public so phase-timing callers (`brink-web`'s perf
    /// counters, `ide_bench`) can split "write the file input" from
    /// "re-establish analysis" without duplicating this composition.
    pub fn refresh_analysis(&mut self) {
        self.sync_db_options();
        self.db.analysis();
    }

    /// Get the underlying project database (for queries that need it).
    pub fn db(&self) -> &ProjectDb {
        &self.db
    }

    /// The file at `path`, for an editor tool to work on.
    pub fn open_file(&self, path: &str) -> Option<crate::OpenFile<'_>> {
        Some(crate::OpenFile {
            db: &self.db,
            file: self.file_id(path)?,
            indent: self.project_settings().indent,
        })
    }

    /// The project's analysis — the db's memoized `analysis_query` (option
    /// A). Always `Some`: an empty project analyzes to an empty result.
    /// The `Option` shape is kept for the ~40 existing consumers whose
    /// `None` arms became vacuous (fresh sessions no longer silently skip
    /// gates that treated `None` as "nothing to check").
    ///
    /// Borrow invariant: the returned reference is tied to the db's salsa
    /// storage — hold it across `&self` queries freely (every current
    /// consumer does exactly that), never across a `&mut self` call.
    pub fn analysis(&self) -> Option<&AnalysisResult> {
        Some(self.db.analysis())
    }

    /// Re-analyze the project with `overlay` (project-relative path → source)
    /// replacing the on-disk content of matching files, **without mutating this
    /// session**. Files absent from the overlay keep their current source.
    ///
    /// Returns the fresh analysis paired with the throwaway `ProjectDb` it was
    /// run against — the db reassigns `FileId`s, so callers must resolve any
    /// `FileId` in the result (paths, sources) through the returned db, not
    /// through this session.
    ///
    /// Used by safe-rename (and other hypothetical refactors) to gate on the
    /// diagnostics an edit *would* introduce before applying it. This re-lowers
    /// every file, so it is for one-shot author actions — never a hot path.
    #[must_use]
    pub fn analyze_overlay(
        &self,
        overlay: &std::collections::BTreeMap<String, String>,
    ) -> (AnalysisResult, ProjectDb) {
        let mut db = ProjectDb::new();
        for id in self.db.file_ids() {
            let Some(path) = self.db.file_path(id) else {
                continue;
            };
            let source = overlay
                .get(path)
                .cloned()
                .or_else(|| self.db.source(id).map(str::to_owned))
                .unwrap_or_default();
            db.update_file(path, source);
        }
        if let Some(entry) = self.db.entry().and_then(|entry| self.db.file_path(entry)) {
            db.set_entry(entry);
        }
        // The gate db's own options input (#1553), so any query a caller
        // reads back off the returned db is judged under the same policy as
        // the session's — not `AnalysisOptions::default()`.
        db.set_analysis_options(self.analysis_options());
        // The throwaway db's OWN `analysis_query` (option A, 2026-08-24 —
        // one engine): the gate's baseline is the session db's analysis, so
        // the overlay must be judged by the exact same road, or the
        // road-difference reads as "introduced" diagnostics. That was a real
        // bug in the monolith-road version this replaced: the db road
        // classifies nativeness per FILE while `analyze_with_modules` took
        // one project-wide flag, so a mixed set (mounted `.brink` stdlib in
        // an ink project) got the ink arm's `E051` over the stdlib in the
        // overlay result only — every structural op read as unsafe. Module
        // identity (#1526), module-map diagnostics (#1553), and per-file
        // nativeness (#1358) are all inside `analysis_query` already.
        let result = db.analysis().clone();
        (result, db)
    }

    /// Analyze a *complete* project projection — an explicit `path → source`
    /// map that stands in for the entire file set, **without mutating this
    /// session**. Unlike [`analyze_overlay`](Self::analyze_overlay) (which keeps
    /// the current paths and only substitutes sources), this replaces the whole
    /// project, so files may appear at *different* paths than they do now. Used
    /// by directory rename/move (#314), where the gate must model files that
    /// have relocated to new keys. `entry` is the entry file's path there: which
    /// folder `INCLUDE` paths start at depends on it.
    ///
    /// Returns the fresh analysis paired with the throwaway `ProjectDb` it ran
    /// against — the db owns the new `FileId`s, so callers must resolve any
    /// `FileId` in the result (paths, sources) through the returned db.
    #[must_use]
    pub fn analyze_projection(
        &self,
        projection: &std::collections::BTreeMap<String, String>,
        entry: Option<&str>,
    ) -> (AnalysisResult, ProjectDb) {
        let mut db = ProjectDb::new();
        for (path, source) in projection {
            db.update_file(path, source.clone());
        }
        if let Some(entry) = entry {
            db.set_entry(entry);
        }
        // Same as `analyze_overlay` (#1553): the gate db is judged under the
        // session's options, not the defaults.
        db.set_analysis_options(self.analysis_options());
        // The projected db's OWN `analysis_query` (option A, 2026-08-24 —
        // one engine, same reasoning as `analyze_overlay`). Everything the
        // monolith-road version threaded by hand is inside the query:
        // path-derived module identity after the move (#1526), the map's
        // stem-collision diagnostics a move can introduce (#1553), and
        // per-file extension-derived nativeness at the NEW keys (#1358).
        let result = db.analysis().clone();
        (result, db)
    }

    /// The settings the project is analyzed with, for callers that run an
    /// analysis or a compile of their own.
    #[must_use]
    pub fn analysis_options(&self) -> AnalysisOptions {
        self.options.clone()
    }

    /// Compile the project rooted at `entry` on **this session's own
    /// `ProjectDb`** — the same db the analysis path reads (#1032). Sets the
    /// db's compile entry and analysis options as salsa inputs, then pulls the
    /// memoized `story_data` artifact query. Because compile and analysis now
    /// share one db (one file set, one lowering, one options input), a compile
    /// can never diverge from analysis on manifest/dialect/policy/file-state:
    /// the divergence that produced #1004 (manifest missing from compile) and
    /// its siblings is structurally unrepresentable rather than closed by
    /// wiring each input into a second, throwaway driver.
    ///
    /// `options` are the analysis options to compile under — pass
    /// [`analysis_options`](Self::analysis_options) for the session default, or
    /// an override for a per-call variation (e.g. compile-for-export). They are
    /// written to the db as an input; an unchanged value is a salsa no-op (no
    /// memo invalidation), so repeated compiles under the same options reuse the
    /// warm db's incremental results.
    ///
    /// **Editor diagnostic state and compiles share one truth** (option A,
    /// 2026-08-24 — this paragraph FORMERLY claimed compiles could not
    /// perturb the editor's off-db cached analysis; that cache no longer
    /// exists). A compile under the session's own options (the only
    /// production case — `brink-web` passes `analysis_options()`) is a
    /// guarded no-op on the options input, so it perturbs nothing. A compile
    /// under OVERRIDE options legitimately changes `db.analysis()` for every
    /// subsequent editor query: one db, one options input — an override
    /// caller owns restoring the session's options afterwards
    /// (`sync_db_options` runs on the next edit or setter regardless).
    ///
    /// The returned [`CompileProduct`]'s diagnostics are keyed by [`FileId`]
    /// into **this** db, so a caller resolves each to a path/source through the
    /// same session (`file_path`/`source`) — no throwaway-driver id remapping.
    ///
    /// ## Ruling: this stays on the imperative `set_file`/`set_entry` path (#1385)
    ///
    /// #1361 migrated `brink-web`'s one-shot `compile()`/`compile_fragment()`
    /// onto the #1306 producer (`brink_compiler::project::Project::load` →
    /// `brink_compiler::project::compile(&env)`), but deliberately scope-fenced
    /// `EditorSession::compile_project` — which delegates to this method —
    /// because it drives a different, incremental, live-editing db shared with
    /// `brink-lsp`. #1385 is the owner issue for resolving that fence, and the
    /// deliberate decision is: **do not migrate.** `IdeSession::compile` keeps
    /// pushing salsa inputs directly onto its own long-lived [`ProjectDb`].
    ///
    /// This ruling is scoped to **today's `compile(&Environment)` free
    /// function** (`crates/internal/brink-environment/src/lib.rs`), not to
    /// `Environment` as a value type in the abstract — see the last bullet
    /// below for the alternative that scoping deliberately excludes.
    /// Reasoning:
    ///
    /// - **`compile(&Environment)` is intentionally non-incremental.** Per its
    ///   own doc, it "seeds a **fresh** salsa `ProjectDb`" from a frozen,
    ///   point-in-time value on every call — "no ambient reads, no walk-up, no
    ///   I/O." That is exactly right for a one-shot mount handed a full
    ///   document snapshot per call (the CLI, `brink-web`'s stateless
    ///   `compile()`/`compile_fragment()`). It is exactly wrong for
    ///   `IdeSession`, whose entire reason to exist (see the module doc) is to
    ///   hold **one** persistent `ProjectDb` across many edits and queries so
    ///   an unrelated file's parse/HIR/analysis memos survive a single-file
    ///   keystroke edit. Routing every `compile_project` call through
    ///   *today's* `Project::load`/`compile(&env)` would re-walk the tree,
    ///   re-hash every source, and reseed a brand-new `Driver::new()` db on
    ///   each call (that function's own body does exactly that:
    ///   `set_analysis_options` + `set_file` per key + `set_entry` onto a
    ///   fresh driver) — discarding the incremental state this session exists
    ///   to keep warm, with no compensating benefit.
    /// - **As it stands, it would resurrect the #1004 divergence class.**
    ///   #1032 made compile and analysis share this one db specifically so
    ///   they can never diverge on manifest/dialect/policy/file-state (see
    ///   this method's opening paragraph). *Today's* `Project::load` +
    ///   `compile(&env)` builds an `Environment` from a fresh `SourceTree`
    ///   walk and compiles it on its own freshly-minted `ProjectDb` (via
    ///   `Driver::new()`). Wiring `compile_project` through that entry point
    ///   unmodified would put a *second* db back in the picture alongside
    ///   `IdeSession`'s own. This is a property of `compile`'s current body
    ///   (it always mints a throwaway driver), not an inherent property of
    ///   the `Environment` value type — see below.
    /// - **The live alternative, named and deferred, not dismissed.** A
    ///   `compile_into(&mut Driver, &Environment)` variant — same
    ///   `set_analysis_options`/`set_file`/`set_entry` push, applied to the
    ///   *session's own* `ProjectDb` instead of a fresh one — would preserve
    ///   incrementality outright (salsa's `set_file` is a no-op for unchanged
    ///   content, so unrelated files' memos survive) while keeping exactly
    ///   one db, sidestepping the #1004 divergence concern above by
    ///   construction. That is a real, live alternative, not a hypothetical
    ///   future-salsa escape hatch — it is deliberately **out of scope for
    ///   this ruling** because it requires designing and landing a new
    ///   `brink-environment` entry point, which #1385 did not ask this PR to
    ///   do. It is the natural next step if/when `IdeSession` is revisited to
    ///   compile against `Environment`-shaped input; bring it back as its own
    ///   proposal rather than treating this doc comment as having settled it.
    /// - **The adjacent design question is RESOLVED** (option A, ruled
    ///   2026-08-24): #1347's preserved call — whether live-typing analysis
    ///   routes through `ProjectDb`'s own `analysis_query` — was answered
    ///   yes, and landed; the off-db snapshot road no longer exists. This
    ///   ruling's compile-path conclusion (stay on the session's own
    ///   incremental db) is thereby REINFORCED, not disturbed: compile and
    ///   live analysis now literally share every query, not merely a db.
    ///
    /// **Relationship to the #1306 decision-log entry**
    /// (`docs/decision-log.md`, "Compilation environment as a deterministic,
    /// serializable input" — "producer vs. pure input"): that entry names
    /// `set_file`/`set_entry`/`set_analysis_options` as exactly the imperative
    /// push `Environment`/`compile(&env)` exists to reify, and folds "the LSP
    /// mount (#1131)" into the producer's scope — i.e. it anticipated
    /// `IdeSession`-shaped mounts eventually feeding `Environment` too. This
    /// ruling is a **narrower, present-tense carve-out**: it does not
    /// contradict #1306's long-run direction, it says today's
    /// `compile(&Environment)` shape (one throwaway db per call) is not yet
    /// the right fit for `IdeSession`'s incremental db, pending the
    /// `compile_into`-style seam above.
    ///
    /// # Errors
    /// Returns [`CompileEntryError::EntryNotFound`] if `entry` is not a file
    /// loaded in this session.
    pub fn compile(
        &mut self,
        entry: &str,
        options: &AnalysisOptions,
    ) -> Result<CompileProduct, CompileEntryError> {
        if self.db.set_entry(entry).is_none() {
            return Err(CompileEntryError::EntryNotFound(entry.to_owned()));
        }
        // Change-guarded like `sync_db_options` (#2885's resolution): an
        // equal-options compile must not stamp the revision — under option A
        // that would cold-invalidate the very analysis the editor reads.
        if self.db.analysis_options() != options {
            self.db.set_analysis_options(options.clone());
        }
        // `story_data()` is `Some` whenever an entry is set (just done above);
        // clone the memoized product out so the borrow on the db ends here.
        Ok(self.db.story_data().cloned().unwrap_or_default())
    }

    /// Look up a file's ID by path.
    pub fn file_id(&self, path: &str) -> Option<FileId> {
        self.db.file_id(path)
    }

    /// Project-relative paths of the current compile closure (#3017) —
    /// keyed by the entry the most recent [`compile`](Self::compile) set
    /// (`ProjectDb::compilation_closure`). Empty before any compile. Files
    /// the session holds but this list omits are on disk, not in the
    /// story — the "not analyzed" banner/marks read exactly that
    /// difference.
    pub fn compilation_closure_paths(&self) -> Vec<String> {
        self.db
            .compilation_closure()
            .into_iter()
            .filter_map(|id| self.db.file_path(id).map(str::to_owned))
            .collect()
    }

    /// Get the HIR for a file.
    pub fn hir(&self, id: FileId) -> Option<&HirFile> {
        self.db.hir(id)
    }

    /// Get the symbol manifest for a file.
    pub fn manifest(&self, id: FileId) -> Option<&SymbolManifest> {
        self.db.manifest(id)
    }

    /// Get the source text for a file.
    pub fn source(&self, id: FileId) -> Option<&str> {
        self.db.source(id)
    }

    /// Get the path for a file.
    pub fn file_path(&self, id: FileId) -> Option<&str> {
        self.db.file_path(id)
    }

    /// Whether `id` is a `.brink` file rather than an `.ink` one.
    pub fn is_native(&self, id: FileId) -> bool {
        self.db.is_native(id)
    }
}

impl Default for IdeSession {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use brink_ir::{
        BaseType, Constraint, DiagnosticCode, ExternalKind, HostManifest, ManifestExternal,
        ManifestParam, SemanticTypeDef, TypeRef,
    };

    use super::{
        AnalysisOptions, Dialect, ExternalCheckSeverity, IdeSession,
        SemanticTypeDiagnosticSeverity, TypePolicy,
    };

    fn color_manifest() -> HostManifest {
        HostManifest {
            markup: Vec::new(),
            externals: vec![ManifestExternal {
                name: "tint".into(),
                params: vec![ManifestParam {
                    name: "c".into(),
                    ty: TypeRef("color".into()),
                }],
                returns: TypeRef::default(),
                kind: ExternalKind::Presentation,
                doc: None,

                widgets: vec![],
                path: Vec::new(),
            }],
            types: vec![SemanticTypeDef {
                name: "color".into(),
                base: BaseType::String,
                constraint: Some(Constraint::Enum {
                    values: vec!["#FF0000".into()],
                }),
                values: None,
                widget: None,
            }],
        }
    }

    const SRC: &str = "EXTERNAL tint(c)\n~ tint(\"nope\")\n-> END\n";

    #[test]
    fn registered_manifest_drives_checks_and_enrichment() {
        let mut session = IdeSession::new();
        session.update_and_analyze("t.ink", SRC.to_string());
        session.set_host_manifest(color_manifest());
        let analysis = session.analysis().expect("analysis");

        // Enrichment is surfaced.
        assert!(
            analysis
                .symbol_meta
                .values()
                .any(|m| m.kind == ExternalKind::Presentation),
            "symbol_meta should carry the registered kind"
        );
        // The closed-domain (enum) violation on the literal "nope" is flagged.
        assert!(
            analysis
                .diagnostics
                .iter()
                .any(|d| d.code == DiagnosticCode::E042),
            "expected E042, got {:?}",
            analysis.diagnostics
        );
    }

    #[test]
    fn external_check_off_suppresses_diagnostics() {
        let mut session = IdeSession::new();
        session.update_and_analyze("t.ink", SRC.to_string());
        session.set_external_check(ExternalCheckSeverity::Off);
        session.set_host_manifest(color_manifest());
        let analysis = session.analysis().expect("analysis");

        assert!(
            !analysis
                .diagnostics
                .iter()
                .any(|d| d.code == DiagnosticCode::E042),
            "Off should suppress manifest diagnostics"
        );
        // ...but enrichment is still built.
        assert!(!analysis.symbol_meta.is_empty(), "meta built even when Off");
    }

    // ── Markup vocabulary (#1733, docs/prose-dialect-spec.md §4.2) ──────
    //
    // End-to-end through the surface a host actually drives: register a
    // manifest on a live session (the same call `@brink-lang/web`'s
    // `EditorHandle::set_host_manifest` makes) and read the diagnostics the
    // editor renders. Nothing below reaches into the analyzer pass directly.

    /// Native prose with one declared tag and one undeclared one.
    const MARKUP_SRC: &str =
        "flow a() {\n  <wave amount=\"3\">shimmer</wave> <glitch>zap</glitch>\n}\n";

    fn markup_manifest() -> HostManifest {
        HostManifest {
            markup: vec![brink_ir::ManifestSpanKind {
                name: "wave".into(),
                attrs: vec![brink_ir::ManifestSpanAttr {
                    name: "amount".into(),
                    required: false,
                    ty: None,
                }],
            }],
            ..HostManifest::default()
        }
    }

    #[test]
    fn markup_is_freeform_with_no_manifest_registered() {
        let mut session = IdeSession::new();
        session.update_and_analyze("t.brink", MARKUP_SRC.to_string());
        let analysis = session.analysis().expect("analysis");

        assert!(
            !analysis
                .diagnostics
                .iter()
                .any(|d| matches!(d.code, DiagnosticCode::E164 | DiagnosticCode::E165)),
            "freeform-by-default: undeclared markup must not be diagnosed: {:?}",
            analysis.diagnostics
        );
    }

    #[test]
    fn markup_is_still_freeform_under_an_externals_only_manifest() {
        // A host that registers a manifest for its *externals* has not opted
        // into markup checking — `markup` is the only key that tightens.
        let mut session = IdeSession::new();
        session.update_and_analyze("t.brink", MARKUP_SRC.to_string());
        session.set_host_manifest(color_manifest());
        let analysis = session.analysis().expect("analysis");

        assert!(
            !analysis
                .diagnostics
                .iter()
                .any(|d| matches!(d.code, DiagnosticCode::E164 | DiagnosticCode::E165)),
            "an externals-only manifest must not enable markup checking: {:?}",
            analysis.diagnostics
        );
    }

    #[test]
    fn a_declared_markup_vocabulary_diagnoses_the_undeclared_tag_only() {
        let mut session = IdeSession::new();
        session.update_and_analyze("t.brink", MARKUP_SRC.to_string());
        session.set_host_manifest(markup_manifest());
        let analysis = session.analysis().expect("analysis");

        let markup: Vec<_> = analysis
            .diagnostics
            .iter()
            .filter(|d| matches!(d.code, DiagnosticCode::E164 | DiagnosticCode::E165))
            .collect();
        assert_eq!(
            markup.len(),
            1,
            "exactly the undeclared `<glitch>` should be flagged: {:?}",
            analysis.diagnostics
        );
        assert_eq!(markup[0].code, DiagnosticCode::E164);
        assert!(
            markup[0].message.contains("<glitch>"),
            "message must name the tag: {}",
            markup[0].message
        );
    }

    #[test]
    fn clearing_the_manifest_returns_markup_to_freeform() {
        let mut session = IdeSession::new();
        session.update_and_analyze("t.brink", MARKUP_SRC.to_string());
        session.set_host_manifest(markup_manifest());
        session.clear_host_manifest();
        let analysis = session.analysis().expect("analysis");

        assert!(
            !analysis
                .diagnostics
                .iter()
                .any(|d| matches!(d.code, DiagnosticCode::E164 | DiagnosticCode::E165)),
            "clearing the manifest must restore the freeform default: {:?}",
            analysis.diagnostics
        );
    }

    #[test]
    fn the_salsa_compile_path_also_reports_markup_diagnostics_as_warnings() {
        // The three tests above read the off-db background analysis (what the
        // editor squiggles). This one drives `compile`, the *other* consumer
        // — `brink-web`'s `EditorSession::compile` returns `product.warnings`
        // to JS as its `warnings` array — so the db's
        // `per_file_diagnostics_query` reaches the check too, and a project
        // compiling with a declared vocabulary really does see it.
        let mut session = IdeSession::new();
        session.update_and_analyze(
            "main.brink",
            "flow main() {\n  <glitch>zap</glitch>\n  -> END\n}\n".to_string(),
        );
        let options = AnalysisOptions {
            dialect: Dialect::Brink,
            types: Some(TypePolicy::Strict),
            host_manifest: Some(markup_manifest()),
            ..Default::default()
        };
        let product = session
            .compile("main.brink", &options)
            .expect("entry file is loaded");

        assert!(
            product
                .warnings
                .iter()
                .any(|d| d.code == DiagnosticCode::E164),
            "expected E164 in compile warnings: errors={:?} warnings={:?}",
            product.errors,
            product.warnings
        );
        // A `Warning` never blocks the artifact — freeform-by-default's
        // sibling guarantee: tightening the vocabulary reports, it does not
        // stop a project from compiling until `[lints]` says so.
        assert!(
            product.story.is_some(),
            "a markup warning must not block the story: {:?}",
            product.errors
        );
    }

    /// #532: ink with a host semantic type param and no registered manifest.
    const HOST_TYPE_SRC: &str = "\
/// @param who {actor_id}
EXTERNAL add_state(who)
";

    #[test]
    fn semantic_type_check_defaults_to_tolerant_with_no_manifest() {
        let mut session = IdeSession::new();
        session.update_and_analyze("t.ink", HOST_TYPE_SRC.to_string());
        let analysis = session.analysis().expect("analysis");

        assert!(
            !analysis
                .diagnostics
                .iter()
                .any(|d| d.code == DiagnosticCode::E040),
            "default (Tolerant) with no manifest: no E040: {:?}",
            analysis.diagnostics
        );
    }

    #[test]
    fn semantic_type_check_error_diagnoses_with_no_manifest() {
        let mut session = IdeSession::new();
        session.update_and_analyze("t.ink", HOST_TYPE_SRC.to_string());
        session.set_semantic_type_check(SemanticTypeDiagnosticSeverity::Error);
        let analysis = session.analysis().expect("analysis");

        assert!(
            analysis
                .diagnostics
                .iter()
                .any(|d| d.code == DiagnosticCode::E040),
            "Error with no manifest: E040 fires: {:?}",
            analysis.diagnostics
        );
    }

    /// #611: a `~ { … }` multi-line logic block is brink-extension syntax
    /// (docs/t1b-surface-spec.md §1) — flagged `E051` under the default
    /// `StrictInk` dialect, silent under `Brink`.
    const BRINK_EXT_SRC: &str = "~ {\n    temp x = 0\n}\n-> END\n";

    #[test]
    fn strict_ink_default_flags_e051_on_extension_syntax() {
        let mut session = IdeSession::new();
        session.update_and_analyze("t.ink", BRINK_EXT_SRC.to_string());
        let analysis = session.analysis().expect("analysis");

        assert!(
            analysis
                .diagnostics
                .iter()
                .any(|d| d.code == DiagnosticCode::E051),
            "StrictInk default: E051 stands: {:?}",
            analysis.diagnostics
        );
    }

    #[test]
    fn set_language_dialect_brink_suppresses_e051_on_analyze() {
        let mut session = IdeSession::new();
        session.update_and_analyze("t.ink", BRINK_EXT_SRC.to_string());
        session.set_language_dialect(Dialect::Brink);
        let analysis = session.analysis().expect("analysis");

        assert!(
            !analysis
                .diagnostics
                .iter()
                .any(|d| d.code == DiagnosticCode::E051),
            "brink dialect: no E051 on valid extension syntax: {:?}",
            analysis.diagnostics
        );
    }

    #[test]
    fn set_language_dialect_reanalyzes_files_added_afterward() {
        // The dialect is set before the file is even loaded — `reanalyze`
        // must be picked up by the subsequent `update_and_analyze` (which
        // re-snapshots and re-reads `language_dialect`), not just by files
        // present at `set_language_dialect` time.
        let mut session = IdeSession::new();
        session.set_language_dialect(Dialect::Brink);
        session.update_and_analyze("t.ink", BRINK_EXT_SRC.to_string());
        let analysis = session.analysis().expect("analysis");

        assert!(
            !analysis
                .diagnostics
                .iter()
                .any(|d| d.code == DiagnosticCode::E051),
            "brink dialect set before load: no E051: {:?}",
            analysis.diagnostics
        );
    }

    #[test]
    fn analyze_overlay_and_analyze_projection_respect_declared_dialect() {
        let mut session = IdeSession::new();
        session.update_and_analyze("t.ink", "-> END\n".to_string());
        session.set_language_dialect(Dialect::Brink);

        let mut overlay = std::collections::BTreeMap::new();
        overlay.insert("t.ink".to_string(), BRINK_EXT_SRC.to_string());
        let (overlay_result, _db) = session.analyze_overlay(&overlay);
        assert!(
            !overlay_result
                .diagnostics
                .iter()
                .any(|d| d.code == DiagnosticCode::E051),
            "analyze_overlay: brink dialect carries through: {:?}",
            overlay_result.diagnostics
        );

        let mut projection = std::collections::BTreeMap::new();
        projection.insert("t.ink".to_string(), BRINK_EXT_SRC.to_string());
        let (projection_result, _db) = session.analyze_projection(&projection, None);
        assert!(
            !projection_result
                .diagnostics
                .iter()
                .any(|d| d.code == DiagnosticCode::E051),
            "analyze_projection: brink dialect carries through: {:?}",
            projection_result.diagnostics
        );
    }

    /// #660/#1127: with no explicit `set_type_policy`, the effective policy
    /// is the dialect-keyed default (2026-07-19 ruling) — `Gradual` under
    /// the default `StrictInk` dialect (byte-identical to pre-#619
    /// behavior), `Strict` once the dialect is `Brink`.
    #[test]
    fn type_policy_default_is_dialect_keyed() {
        let mut session = IdeSession::new();
        assert_eq!(session.type_policy(), TypePolicy::Gradual);
        assert_eq!(
            session.analysis_options().type_policy(),
            TypePolicy::Gradual,
            "analysis_options must mirror the resolved default"
        );

        session.set_language_dialect(Dialect::Brink);
        assert_eq!(session.type_policy(), TypePolicy::Strict);
        assert_eq!(
            session.analysis_options().type_policy(),
            TypePolicy::Strict,
            "brink dialect with no explicit types defaults strict (#1127)"
        );
    }

    /// #660 (TM-3 basic reachability): `types = strict` under the default
    /// `StrictInk` dialect is a project-level config error (`E064`) — the
    /// IDE surface must reach this the same way the compiler CLI's
    /// `--types strict --dialect strict-ink` does.
    #[test]
    fn set_type_policy_strict_with_strict_ink_dialect_is_config_error() {
        let mut session = IdeSession::new();
        session.update_and_analyze("t.ink", "-> END\n".to_string());
        session.set_type_policy(TypePolicy::Strict);
        let analysis = session.analysis().expect("analysis");

        assert!(
            analysis
                .diagnostics
                .iter()
                .any(|d| d.code == brink_ir::DiagnosticCode::E064),
            "types=strict + dialect=strict-ink (default): expected E064: {:?}",
            analysis.diagnostics
        );
    }

    /// #660: with `dialect = brink`, `types = strict` turns on the
    /// Unknown-escape check (`E065`) on `analyze` — proving the setter
    /// reaches the real strict-mode checks, not just the config-error path.
    #[test]
    fn set_type_policy_strict_with_brink_dialect_flags_unknown_escape() {
        let mut session = IdeSession::new();
        session.set_language_dialect(Dialect::Brink);
        session.set_type_policy(TypePolicy::Strict);
        session.update_and_analyze("t.ink", "=== noop(x) ===\nHello.\n-> DONE\n".to_string());
        let analysis = session.analysis().expect("analysis");

        assert!(
            analysis
                .diagnostics
                .iter()
                .any(|d| d.code == brink_ir::DiagnosticCode::E065),
            "types=strict + dialect=brink: expected E065 on unused param `x`: {:?}",
            analysis.diagnostics
        );
    }

    /// `types` is a setting for `.ink`: a native file compiles the same
    /// whatever it says, and is always strictly typed.
    #[test]
    fn compiling_a_native_file_ignores_the_types_setting() {
        for types in [None, Some(TypePolicy::Gradual), Some(TypePolicy::Strict)] {
            let options = AnalysisOptions {
                types,
                ..Default::default()
            };
            let mut session = IdeSession::new();
            let mut compile = |source: &str| {
                session.update_and_analyze("main.brink", source.to_owned());
                let product = session
                    .compile("main.brink", &options)
                    .expect("entry file is loaded");
                let errors: Vec<_> = product.errors.iter().map(|d| d.code).collect();
                (errors, product.story.is_some())
            };
            assert_eq!(
                compile("flow main() {\n  Hello. -> END\n}\n"),
                (vec![], true),
                "types = {types:?}"
            );
            assert_eq!(
                compile("fn f(x) {\n  return x;\n}\n\nflow main() {\n  Hello. -> END\n}\n"),
                (vec![brink_ir::DiagnosticCode::E065; 2], false),
                "types = {types:?}"
            );
        }
    }

    /// #1127 (default flip): under `dialect = brink` with NO explicit
    /// `set_type_policy`, the effective policy is `Strict`, so the
    /// Unknown-escape check fires — the strict default reaches the analysis
    /// path without any opt-in call.
    #[test]
    fn brink_dialect_default_flags_unknown_escape() {
        let mut session = IdeSession::new();
        session.set_language_dialect(Dialect::Brink);
        session.update_and_analyze("t.ink", "=== noop(x) ===\nHello.\n-> DONE\n".to_string());
        let analysis = session.analysis().expect("analysis");

        assert!(
            analysis
                .diagnostics
                .iter()
                .any(|d| d.code == brink_ir::DiagnosticCode::E065),
            "brink-dialect default is strict (#1127): expected E065: {:?}",
            analysis.diagnostics
        );
    }

    /// #1127: `set_type_policy(Gradual)` remains the explicit opt-out knob
    /// under `dialect = brink` — the same construct is silent again.
    #[test]
    fn explicit_gradual_opt_out_suppresses_unknown_escape() {
        let mut session = IdeSession::new();
        session.set_language_dialect(Dialect::Brink);
        session.set_type_policy(TypePolicy::Gradual);
        session.update_and_analyze("t.ink", "=== noop(x) ===\nHello.\n-> DONE\n".to_string());
        let analysis = session.analysis().expect("analysis");

        assert!(
            !analysis
                .diagnostics
                .iter()
                .any(|d| d.code == brink_ir::DiagnosticCode::E065),
            "explicit gradual opt-out must not flag E065: {:?}",
            analysis.diagnostics
        );
    }

    /// #660: `analyze_overlay`/`analyze_projection` must carry the declared
    /// types policy through to their gate-check passes too, mirroring the
    /// existing dialect coverage.
    #[test]
    fn analyze_overlay_and_analyze_projection_respect_declared_type_policy() {
        let mut session = IdeSession::new();
        session.update_and_analyze("t.ink", "-> END\n".to_string());
        session.set_language_dialect(Dialect::Brink);
        session.set_type_policy(TypePolicy::Strict);

        let mut overlay = std::collections::BTreeMap::new();
        overlay.insert(
            "t.ink".to_string(),
            "=== noop(x) ===\nHello.\n-> DONE\n".to_string(),
        );
        let (overlay_result, _db) = session.analyze_overlay(&overlay);
        assert!(
            overlay_result
                .diagnostics
                .iter()
                .any(|d| d.code == brink_ir::DiagnosticCode::E065),
            "analyze_overlay: strict types policy carries through: {:?}",
            overlay_result.diagnostics
        );

        let mut projection = std::collections::BTreeMap::new();
        projection.insert(
            "t.ink".to_string(),
            "=== noop(x) ===\nHello.\n-> DONE\n".to_string(),
        );
        let (projection_result, _db) = session.analyze_projection(&projection, None);
        assert!(
            projection_result
                .diagnostics
                .iter()
                .any(|d| d.code == brink_ir::DiagnosticCode::E065),
            "analyze_projection: strict types policy carries through: {:?}",
            projection_result.diagnostics
        );
    }

    #[test]
    fn projection_cache_shares_and_invalidates() {
        let mut s = IdeSession::new();
        let file = s.update_and_analyze("main.ink", "=== a ===\n-> DONE\n".to_owned());

        let p1 = s.projection(file).expect("projection");
        let p2 = s.projection(file).expect("projection");
        assert!(Arc::ptr_eq(&p1, &p2), "same generation → shared Arc");

        // A source update invalidates: new Arc, new content.
        let file = s.update_and_analyze("main.ink", "=== a ===\n=== b ===\n-> DONE\n".to_owned());
        let p3 = s.projection(file).expect("projection");
        assert!(!Arc::ptr_eq(&p1, &p3), "update → fresh projection");

        // With analysis present the cached flavor carries identity.
        assert!(
            p3.spans.iter().any(|sp| sp.def_id.is_some()),
            "identity-joined flavor cached when analysis exists"
        );
    }

    // ── set_analysis_options (issue #2334) ──────────

    #[test]
    fn set_analysis_options_uses_exactly_what_it_is_given() {
        let mut session = IdeSession::new();
        session.set_language_dialect(Dialect::StrictInk);
        session.set_deny_warnings(Some(false));
        let options = AnalysisOptions {
            host_manifest: Some(color_manifest()),
            external_check: ExternalCheckSeverity::Off,
            semantic_type_check: SemanticTypeDiagnosticSeverity::Error,
            dialect: Dialect::Brink,
            types: Some(TypePolicy::Gradual),
            lints: brink_db::LintPolicy {
                deny_warnings: true,
                ..brink_db::LintPolicy::default()
            },
            emit_debug_info: false,
            conventions: Some("conventions.brink".to_owned()),
        };
        session.set_analysis_options(options.clone());
        assert_eq!(session.analysis_options(), options);
        assert_eq!(session.db().analysis_options(), &options);
    }

    /// Regression for the actual bug pattern (#1880/#2317): a producer that
    /// resolves `AnalysisOptions` from `brink.toml` and forwards it through
    /// this one seam reaches the `E169` confinement check exactly like the
    /// db-direct path does — proving the seam's `conventions` forwarding is
    /// live end to end, not merely a field assignment nobody reads.
    #[test]
    fn set_analysis_options_conventions_reaches_the_confinement_check() {
        // Mirrors `brink-web`'s
        // `compile_project_does_not_misfire_e169_once_conventions_reaches_the_editor_session`
        // fixture exactly (a claim handler and the flow it claims into, in
        // one file) — proven end to end there through `EditorSession`; here
        // through `IdeSession::set_analysis_options` directly.
        const CLAIMING_HANDLER: &str = "@[convention(claims = \"^INT\\\\. (?<place>.+)$\", \
             order = 10)]\nfn interior(place: content) {\n  return place;\n}\n";
        let mut session = IdeSession::new();
        session.update_and_analyze(
            "conventions.brink",
            format!("{CLAIMING_HANDLER}flow main() {{\n  INT. MARKET SQUARE\n}}\n"),
        );

        // No `conventions` pointer registered yet: the handler above is
        // unconfined, so `E169` fires — sanity that the fixture actually
        // reaches the check before asserting the fix clears it.
        let unconfined = session.analysis().expect("analysis");
        assert!(
            unconfined
                .diagnostics
                .iter()
                .any(|d| d.code == DiagnosticCode::E169),
            "sanity: an unconfigured conventions pointer must misfire E169: {:?}",
            unconfined.diagnostics
        );

        // Registering the pointer through the seam must clear it.
        session.set_analysis_options(AnalysisOptions {
            conventions: Some("conventions.brink".to_owned()),
            ..AnalysisOptions::default()
        });
        let confined = session.analysis().expect("analysis");
        assert!(
            !confined
                .diagnostics
                .iter()
                .any(|d| d.code == DiagnosticCode::E169),
            "set_analysis_options's conventions forwarding must reach the confinement check: {:?}",
            confined.diagnostics
        );
    }
}
