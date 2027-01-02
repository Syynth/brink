//! The project's settings, resolved from `brink.toml`, command-line flags and
//! editor calls.
//!
//! They stop here. The analyzer gets [`Checks`](brink_analyzer::Checks) for
//! each file and [`HostChecks`] for the project, and never sees a setting
//! that names a language.

use std::collections::BTreeMap;

use brink_analyzer::{ExternalCheckSeverity, HostChecks, SemanticTypeDiagnosticSeverity};
use brink_ir::{DiagnosticCode, HostManifest};
use brink_project_config::{ConfigWarning, Dialect, LintLevel, ProjectConfig, TypePolicy};

use brink_source_tree::Language;

use crate::{LintPolicy, resolve_type_policy};

/// Tooling options for analysis: the registered host manifest and the
/// severity policy for its external checks. Defaults to no manifest.
///
/// `PartialEq`/`Eq` + serde are the #1306 requirement: `AnalysisOptions` is
/// the resolved-policy slot of the serializable, content-addressed
/// [`Environment`](../brink_environment/struct.Environment.html) input value,
/// so the whole `Environment` can be hashed, cached on, and diffed.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct AnalysisOptions {
    /// The registered host-capability manifest, if any.
    pub host_manifest: Option<HostManifest>,
    /// Severity policy for manifest-driven external diagnostics.
    pub external_check: ExternalCheckSeverity,
    /// Severity policy for unknown-semantic-type diagnostics (`E040`).
    /// Defaults to `Tolerant` (the #339/#527 default-tolerant path); raise to
    /// `Error` to re-enable strict checking with no manifest registered
    /// (#532).
    pub semantic_type_check: SemanticTypeDiagnosticSeverity,
    /// T1b compiler dialect: gates brink-extension syntax (blocks, sigil
    /// literals, indexing). Defaults to `StrictInk` — an authoring-time/
    /// tooling input only, mount-time (CLI flag) in T1b-1; project-file
    /// config is out of scope (docs/t1b-surface-spec.md §1, #368 precedent).
    pub dialect: Dialect,
    /// TM-3 typed-mode policy (docs/typed-mode-spec.md §1). `None` means
    /// "the project never said" — the effective policy is then keyed on the
    /// dialect via [`crate::resolve_type_policy`] (issue #1127, ruled 2026-07-19):
    /// `Brink` → `Strict`, `StrictInk` → `Gradual` (forever — the oracle
    /// corpus is anchored to it). `Some(_)` is an explicit choice (CLI flag,
    /// `brink.toml`, editor API) and always wins. Read the effective policy
    /// via [`AnalysisOptions::type_policy`], never this field directly.
    ///
    /// `Strict` requires `dialect = Brink` (a config error otherwise,
    /// `E064`) and turns on `Unknown`/`Conflicted`-escape errors, the
    /// boundary annotation-firewall exemption, and auto-wires `E063`
    /// (annotation-vs-inference mismatch) into production. Authoring-time/
    /// tooling input only — never embedded in `.inkb`, mirroring `dialect`.
    pub types: Option<TypePolicy>,
    /// Resolved `[lints]` policy (issue #1160): per-code severity overrides
    /// plus `deny-warnings`. `LintPolicy::default()` (empty overrides,
    /// `deny_warnings: false`) is a no-op — every diagnostic keeps its
    /// [`brink_ir::DiagnosticCode::severity`] default, byte-identical to
    /// pre-#1160 behavior. Resolved once, here, via
    /// [`AnalysisOptions::from_config`] — read through
    /// [`crate::effective_severity`], never this field directly.
    pub lints: LintPolicy,
    /// D6 (`docs/debugger-spec.md` §1.2/§2, issue #3184): emit the
    /// `SectionKind::DebugInfo` bytecode-offset → source-range section.
    /// Mount-time/authoring-time input only, mirroring `dialect`/`types` —
    /// **never embedded in `.inkb` when `false`** (the default): a
    /// release-exported story never carries this flag's effect, per the
    /// ship-policy ruling that keeps every release artifact byte-identical
    /// regardless of this field. `true` for a dev/studio compile or the
    /// CLI's explicit `brink compile --debug-info` flag.
    pub emit_debug_info: bool,
    /// `brink.toml`'s `[project] conventions` pointer (docs/prose-dialect-spec.md
    /// §3.4), if set: a built-in preset name or a project-relative path to
    /// the project's conventions module. `None` means no conventions
    /// module is configured. Consumed by the confinement check (issue
    /// #1844, `E169`) that requires pattern-claiming `@[convention(claims =
    /// "…", order = N)]` handlers to live in the one file this names — resolving the
    /// pointer against real project/module identity needs `brink-db`'s
    /// path machinery, so this crate only carries the raw string through,
    /// the same posture [`Self::types`]/[`Self::dialect`] have toward their
    /// own project-file-authored values. Authoring-time/tooling input
    /// only, mirroring every other `AnalysisOptions` field — never embedded
    /// in `.inkb`.
    ///
    /// Renamed from `elements` by issue #2180 (the key predates the split
    /// of `@[element]` from `@[convention]`, docs/decision-log.md's
    /// 2026-08-03 ruling). `brink-project-config::ProjectConfig` still
    /// accepts the old `[project] elements` spelling as a deprecated,
    /// warning-emitting alias — see [`ProjectConfig::conventions`]'s own
    /// doc comment — but by the time a `ProjectConfig` reaches
    /// [`Self::from_config`] the two keys have already been
    /// reconciled into that one field, so there is nothing alias-specific
    /// for this crate to do.
    ///
    /// A preset-shaped value (issue #1874) is validated by
    /// [`Self::from_config`] against the closed built-in-preset
    /// set *before* it lands here — an unrecognized bare name never
    /// reaches this field (a `ConfigWarning` is returned instead), the same
    /// "invalid entries never make it into the resolved policy" posture
    /// `[lints]`'s [`validate_lint_code`] gate uses. A path-shaped value is
    /// never rejected by that check (see
    /// [`is_path_shaped_conventions_pointer`]).
    pub conventions: Option<String>,
}

impl AnalysisOptions {
    /// The effective `types` policy for this options set — the one
    /// resolution seam (issue #1127): an explicit [`Self::types`] wins;
    /// otherwise the dialect-keyed default from [`crate::resolve_type_policy`].
    #[must_use]
    pub fn type_policy(&self) -> TypePolicy {
        resolve_type_policy(self.dialect, self.types)
    }

    /// The settings about the host, which are the only ones the analyzer
    /// reads.
    #[must_use]
    pub fn host_checks(&self) -> HostChecks<'_> {
        HostChecks {
            manifest: self.host_manifest.as_ref(),
            external_check: self.external_check,
            semantic_type_check: self.semantic_type_check,
        }
    }

    /// The options a parsed `brink.toml` gives, and a warning for each thing
    /// in it that isn't used. A setting the file doesn't have gets its
    /// default, so the result only depends on `config`.
    ///
    /// `brink-project-config` doesn't know the diagnostic codes, so this is
    /// where the keys of `[lints]` and `[fix]` are checked against the real
    /// ones. A key that isn't a code, or a `[lints]` key whose severity can't
    /// be changed, gets a warning and isn't used.
    ///
    /// What the program was told by its own flags goes on top of the result:
    /// see [`OptionOverrides::apply_to`](crate::OptionOverrides::apply_to).
    /// [`Settings`](crate::Settings) does both.
    #[must_use]
    pub fn from_config(config: &ProjectConfig) -> (Self, Vec<ConfigWarning>) {
        let mut options = Self {
            dialect: config.dialect.unwrap_or_default(),
            types: config.types,
            ..Self::default()
        };
        let mut warnings = Vec::new();
        if let Some(pointer) = config.conventions.as_deref() {
            // Issue #1874: a path-shaped pointer is never validated here —
            // rejecting a valid project-relative custom-module path would
            // break the exact case #1844's confinement rule (`E169`) is
            // built around. Only a bare, preset-shaped name is checked
            // against the closed built-in-preset set.
            if is_path_shaped_conventions_pointer(pointer) {
                options.conventions = Some(pointer.to_owned());
            } else {
                match validate_conventions_preset(pointer, BUILTIN_CONVENTION_PRESETS) {
                    Ok(()) => {
                        options.conventions = Some(pointer.to_owned());
                        // Issue #1720 review finding: recognizing a preset
                        // name in `BUILTIN_CONVENTION_PRESETS` is
                        // validation-only — nothing downstream injects its
                        // handlers into a project's dispatch table yet.
                        // #2080 (landed) mounts the preset's source into
                        // every compiled `Environment`'s manifest, but a
                        // project's own `use` still cannot resolve into it
                        // (needs #1582's pub marker + #2167's confinement),
                        // and `fn conventions()` registration/comptime
                        // (#1840) hasn't landed either.
                        // Silently accepting the name here would leave an
                        // author writing `conventions = "screenplay"` with
                        // zero diagnostics and zero behavior — the exact
                        // "validate against the real set, never silently
                        // drop an unactionable value" failure rule 19h
                        // targets, just inverted (a *recognized* value that
                        // does nothing, not an unrecognized one). So a name
                        // in `BUILTIN_CONVENTION_PRESETS` but not yet in
                        // `INJECTABLE_CONVENTION_PRESETS` still warns, on
                        // the same "warn, never silently drop" channel,
                        // until #2080/#1840 land and this can become a real
                        // no-op.
                        if !INJECTABLE_CONVENTION_PRESETS.contains(&pointer) {
                            warnings.push(ConfigWarning(format!(
                                "[project] conventions = \"{pointer}\" names a recognized \
                                 built-in preset, not injectable yet — no conventions \
                                 applied (#2080/#1840)"
                            )));
                        }
                    }
                    Err(warning) => warnings.push(warning),
                }
            }
        }
        let mut overrides = BTreeMap::new();
        for (code, level) in &config.lints {
            match validate_lint_code(code) {
                Ok(()) => {
                    overrides.insert(code.clone(), *level);
                }
                Err(warning) => warnings.push(warning),
            }
        }
        // `options` has nowhere to put a `[fix]` policy: the code that fixes
        // things reads it from `config`. This only checks the codes.
        for code in config.fix.keys() {
            if let Err(warning) = validate_fix_code(code) {
                warnings.push(warning);
            }
        }
        options.lints = LintPolicy {
            overrides,
            deny_warnings: config.deny_warnings.unwrap_or(false),
        };
        (options, warnings)
    }

    /// Set the severities that the program was told by its own flags or
    /// options, on top of the ones from `brink.toml`. The codes are checked as
    /// [`Self::from_config`] checks the file's, with the same warnings.
    pub fn apply_lint_overrides(
        &mut self,
        overrides: &BTreeMap<String, LintLevel>,
        deny_warnings: Option<bool>,
    ) -> Vec<ConfigWarning> {
        let mut warnings = Vec::new();
        for (code, level) in overrides {
            match validate_lint_code(code) {
                Ok(()) => {
                    self.lints.overrides.insert(code.clone(), *level);
                }
                Err(warning) => warnings.push(warning),
            }
        }
        if let Some(deny_warnings) = deny_warnings {
            self.lints.deny_warnings = deny_warnings;
        }
        warnings
    }
}

/// Validate `code` against the real [`DiagnosticCode`] set (#1160's "resolve
/// a key against the real code set" channel, shared by
/// [`AnalysisOptions::from_config`]'s `[lints]` handling and
/// [`AnalysisOptions::apply_lint_overrides`] — #1373): `Ok(())` if `code` is
/// overridable, otherwise the same-shaped [`ConfigWarning`] both call sites
/// surface, keeping the wording byte-identical regardless of which tier the
/// code came from.
///
/// Overridable is [`DiagnosticCode::is_overridable`] itself now, not a
/// restated copy of it — originally this checked "not `Error`-by-default"
/// directly (#1160's "conservative overridable set": a hard error can never
/// be downgraded by `[lints]`, so it is never even looked up). Issue #1674
/// widened the codes this accepts past `Warning`-base to `Info`/`Hint`-base
/// too (today, only `E157`): the exemption `effective_severity` actually
/// enforces is about `Error`, never reachable through `[lints]` regardless of
/// what this function allows, not about `Warning` being the only overridable
/// base. Issue #3373 widens it again, past "base severity" entirely: the
/// **compat-deny** tier keeps `severity() == Error` (inklecate rejects the
/// program, so brink does too by default) while still being overridable —
/// deferring to [`DiagnosticCode::is_overridable`] rather than re-deriving
/// "not Error" here is what lets that tier's members through without this
/// function drifting out of sync with the predicate `effective_severity`
/// also now consults.
fn validate_lint_code(code: &str) -> Result<(), ConfigWarning> {
    match DiagnosticCode::from_str_code(code) {
        Some(parsed) if parsed.is_overridable() => Ok(()),
        Some(_) => Err(ConfigWarning(format!(
            "[lints] `{code}` is not overridable (its default severity is `Error`); ignored"
        ))),
        None => Err(ConfigWarning(format!(
            "[lints] `{code}` is not a recognized diagnostic code; ignored"
        ))),
    }
}

/// Validate a `[fix]` table code against the real [`DiagnosticCode`] set
/// (issue #3447) — the `[fix]`-table sibling of [`validate_lint_code`],
/// same "warn, never silently drop" [`ConfigWarning`] channel and same
/// wording shape (`docs/autofix-spec.md` §6.1 names this exact function as
/// the still-owed follow-up to #3419's *value*-only validation).
///
/// Unlike [`validate_lint_code`] there is no [`DiagnosticCode::is_overridable`]
/// gate here: `[lints]` restricts *which* codes may have their severity
/// downgraded (a hard error can't be silenced), but `[fix]` only ever
/// changes whether an already-registered fixer is offered/batched — it
/// never touches severity, so a code's overridability says nothing about
/// whether it may carry a fix policy. Every real code is eligible,
/// including an `Error`-default one: `brink_ide::fix::policy::FixPolicy`
/// (the type this resolves into, per `[fix]`'s own #3418 consumer) is the
/// layer that actually decides whether a fixer exists and which tier it
/// is — this function only rejects a code the compiler has never heard of.
fn validate_fix_code(code: &str) -> Result<(), ConfigWarning> {
    match DiagnosticCode::from_str_code(code) {
        Some(_) => Ok(()),
        None => Err(ConfigWarning(format!(
            "[fix] `{code}` is not a recognized diagnostic code; ignored"
        ))),
    }
}

/// The closed set of built-in `[project] conventions` preset names
/// (docs/prose-dialect-spec.md §3.4), checked against a bare, preset-shaped
/// `conventions` value (issue #1874, the remainder of #1844's item 5).
///
/// **`"screenplay"` added by issue #1720** (the built-in screenplay
/// preset), the moment it shipped its authored source at
/// `std/conventions/screenplay.brink` — exactly what this doc comment
/// asked the landing PR to do. This changes ONLY the validation verdict
/// (a project spelling `conventions = "screenplay"` no longer gets the
/// "no built-in preset has shipped yet" warning) — it does **not** mean
/// the pointer is consumed downstream yet. Nothing reads `self.conventions`
/// to actually inject the preset's handlers into a project's dispatch
/// table: `std::conventions::screenplay` has no real `use`-importable
/// module path. #2080 (landed) mounts the preset's source into every
/// compiled `Environment`'s manifest, but a project's own `use` still
/// cannot resolve into it — that needs #1582's pub marker and #2167's
/// closure-scoped confinement, neither built yet — and `fn conventions()`
/// registration/comptime (#1840) hasn't landed either. `brink-db`'s
/// `conventions_confinement_diagnostics_query` still explicitly skips the
/// `E169` confinement check for a preset-shaped pointer, per its own doc,
/// unchanged by this addition.
///
/// **Hardcoded, deliberately, not data-driven** — and this should change
/// once it can. A truly data-driven registry would read the actual
/// `std::conventions::*` module set the project's comptime evaluator
/// produces, but that evaluator-to-project-lowering seam is exactly what
/// issue #1863 tracks as still missing ("no project-level injection point
/// for an evaluated conventions registry"); this crate has no comptime
/// evaluator and no project database to ask. A hardcoded literal is the
/// only thing buildable today without reaching past this issue's fence
/// into #1863's. Once #1863 lands, this list should be replaced by a query
/// against that registry rather than grown further as a literal — a
/// hardcoded set drifting out of sync with the real module set is exactly
/// the kind of silent staleness this closed-set check exists to prevent.
///
/// Renamed from `BUILTIN_ELEMENT_PRESETS` by issue #2180 alongside the
/// `[project] elements` → `[project] conventions` key rename.
const BUILTIN_CONVENTION_PRESETS: &[&str] = &["screenplay"];

/// The subset of [`BUILTIN_CONVENTION_PRESETS`] whose handlers are actually
/// injected into a project's dispatch table today (issue #1720 review
/// finding). Empty: no preset injection mechanism exists yet — #2080's
/// `std::`-namespaced module resolution and #1840's `fn conventions()`
/// registration/comptime are both still open. A name present in
/// [`BUILTIN_CONVENTION_PRESETS`] but absent here is recognized (a
/// correctly spelled built-in preset name, not an unrecognized-name error)
/// but not yet reachable — [`AnalysisOptions::from_config`] warns
/// about that gap explicitly on the same channel rather than silently
/// no-opping, so an author never sees zero diagnostics *and* zero
/// behavior for the same value. Move a name from here to
/// `BUILTIN_CONVENTION_PRESETS`'s sibling list into this one the moment
/// its handlers are actually wired in.
const INJECTABLE_CONVENTION_PRESETS: &[&str] = &[];

/// Validate a preset-shaped `[project] conventions` pointer (already
/// established by the caller, via [`is_path_shaped_conventions_pointer`],
/// to carry no path separator and no `.brink` extension) against
/// `presets`, the closed built-in-preset-name set — `Ok(())` if `pointer`
/// is a recognized name, otherwise a [`ConfigWarning`] naming it, the same
/// "warn, never silently drop" channel [`validate_lint_code`] uses for an
/// unknown `[lints]` code.
///
/// Takes `presets` as a parameter, rather than reading
/// [`BUILTIN_CONVENTION_PRESETS`] directly, so the comparison logic itself
/// is testable against a non-empty registry without needing a real
/// built-in preset to exist yet (see this module's tests) — production
/// code always calls this with the real constant.
fn validate_conventions_preset(pointer: &str, presets: &[&str]) -> Result<(), ConfigWarning> {
    if presets.contains(&pointer) {
        return Ok(());
    }
    if presets.is_empty() {
        // No longer reachable in production since #1720 shipped
        // `"screenplay"` into `BUILTIN_CONVENTION_PRESETS` — kept as its
        // own arm (rather than folded into the `else` below) because the
        // message is meaningfully different: an empty registry means
        // *every* preset-shaped value, including a correctly-spelled one,
        // is unrecognized because nothing has shipped, which is not a typo
        // on the author's part. Still exercised directly by this module's
        // own tests (`validate_conventions_preset`'s `presets` parameter,
        // not the real constant) to pin that distinction.
        Err(ConfigWarning(format!(
            "[project] conventions = \"{pointer}\" names a built-in preset, but no built-in \
             preset has shipped yet (#1720); use a project-relative path to a `.brink` \
             conventions module instead"
        )))
    } else {
        Err(ConfigWarning(format!(
            "[project] conventions = \"{pointer}\" is not a recognized built-in preset name and \
             is not a project-relative path to a `.brink` conventions module (no `/`, `\\`, or \
             `.brink` extension); ignored"
        )))
    }
}

/// Whether a `[project] conventions` pointer names a project-relative path
/// to a `.brink` conventions module, as opposed to a bare built-in preset
/// name (docs/prose-dialect-spec.md §3.4's "either shape" pointer
/// mechanism). A path either contains a directory separator or ends in the
/// `.brink` extension; a bare word (no separator, no extension) is a
/// preset name.
///
/// Shared by two callers so the "is this a path or a preset" classification
/// can never drift between them: `brink-db`'s
/// `conventions_confinement_diagnostics_query` (this module's own `E169`
/// caller) skips the module-confinement check entirely for a preset-shaped
/// pointer — a preset has no project file to compare a claiming handler's
/// own module against (see this module's doc above) — and
/// [`crate::AnalysisOptions::from_config`]'s preset-name
/// validation (issue #1874) skips its closed-set check entirely for a
/// path-shaped pointer — rejecting a valid custom-module path here would
/// break the exact case #1844's confinement rule is built around.
///
/// Renamed from `is_path_shaped_elements_pointer` by issue #2180.
#[must_use]
pub fn is_path_shaped_conventions_pointer(pointer: &str) -> bool {
    pointer.contains('/')
        || pointer.contains('\\')
        || Language::from_extension(pointer) == Some(Language::Native)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use brink_project_config::{Dialect, LintLevel, ProjectConfig, TypePolicy};

    use super::{AnalysisOptions, validate_conventions_preset};

    #[test]
    fn from_config_sets_dialect_and_types() {
        let config = ProjectConfig {
            dialect: Some(Dialect::Brink),
            types: Some(TypePolicy::Strict),
            ..ProjectConfig::default()
        };
        let (options, _) = AnalysisOptions::from_config(&config);
        assert_eq!(options.dialect, Dialect::Brink);
        assert_eq!(options.types, Some(TypePolicy::Strict));
    }

    #[test]
    fn from_config_applies_lint_overrides() {
        let mut config = ProjectConfig::default();
        config.lints.insert("E014".to_owned(), LintLevel::Deny);
        config.lints.insert("E035".to_owned(), LintLevel::Allow);

        let (options, _) = AnalysisOptions::from_config(&config);

        assert_eq!(options.lints.overrides.get("E014"), Some(&LintLevel::Deny));
        assert_eq!(options.lints.overrides.get("E035"), Some(&LintLevel::Allow));
    }

    #[test]
    fn from_config_sets_deny_warnings() {
        let config = ProjectConfig {
            deny_warnings: Some(true),
            ..ProjectConfig::default()
        };

        let (options, _) = AnalysisOptions::from_config(&config);

        assert!(options.lints.deny_warnings);
    }

    #[test]
    fn from_config_rejects_unknown_lint_code() {
        let mut config = ProjectConfig::default();
        // Not a real `DiagnosticCode` — never parses.
        config.lints.insert("E9999".to_owned(), LintLevel::Deny);

        let (options, warnings) = AnalysisOptions::from_config(&config);

        assert!(
            options.lints.overrides.is_empty(),
            "an unknown code must never be merged into the policy"
        );
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].0.contains("E9999"));
    }

    #[test]
    fn from_config_rejects_misspelled_lint_code_case() {
        let mut config = ProjectConfig::default();
        // `DiagnosticCode::from_str_code` is case-sensitive — a lowercase
        // spelling of a real code is not itself a real code.
        config.lints.insert("e014".to_owned(), LintLevel::Deny);

        let (options, warnings) = AnalysisOptions::from_config(&config);

        assert!(options.lints.overrides.is_empty());
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].0.contains("e014"));
    }

    #[test]
    fn from_config_rejects_non_overridable_lint_code() {
        let mut config = ProjectConfig::default();
        // E001 is a real code, but its default severity is `Error`, not
        // `Warning` — never reachable through `effective_severity`'s
        // hard-error exemption, so `[lints]` must not silently accept it.
        assert_eq!(
            brink_ir::DiagnosticCode::E001.severity(),
            brink_ir::Severity::Error
        );
        config.lints.insert("E001".to_owned(), LintLevel::Deny);

        let (options, warnings) = AnalysisOptions::from_config(&config);

        assert!(options.lints.overrides.is_empty());
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].0.contains("E001"));
    }

    #[test]
    fn from_config_reports_no_warnings_for_valid_overridable_codes() {
        let mut config = ProjectConfig::default();
        config.lints.insert("E014".to_owned(), LintLevel::Deny);

        let (_, warnings) = AnalysisOptions::from_config(&config);

        assert!(warnings.is_empty(), "{warnings:?}");
    }

    /// Issue #1674: `E157`'s default severity is `Info`, not `Warning` — the
    /// widened `validate_lint_code` gate (anything short of `Error`) must
    /// still accept a `[lints] E157 = "warn"` override rather than rejecting
    /// it the way the pre-#1674 `Warning`-base-only gate would have.
    #[test]
    fn from_config_accepts_info_base_lint_code() {
        let mut config = ProjectConfig::default();
        assert_eq!(
            brink_ir::DiagnosticCode::E157.severity(),
            brink_ir::Severity::Info
        );
        config.lints.insert("E157".to_owned(), LintLevel::Warn);

        let (options, warnings) = AnalysisOptions::from_config(&config);

        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(options.lints.overrides.get("E157"), Some(&LintLevel::Warn));
    }

    #[test]
    fn from_config_rejects_unknown_fix_code() {
        let mut config = ProjectConfig::default();
        // Not a real `DiagnosticCode` — never parses. Same fixture
        // `from_config_rejects_unknown_lint_code` uses for `[lints]`.
        config
            .fix
            .insert("E9999".to_owned(), brink_project_config::FixPolicy::Auto);

        let (_, warnings) = AnalysisOptions::from_config(&config);

        assert_eq!(warnings.len(), 1, "{warnings:?}");
        assert!(warnings[0].0.contains("E9999"), "{warnings:?}");
        assert!(
            warnings[0].0.contains("[fix]"),
            "the warning must name the table it came from, not `[lints]`'s \
             wording: {warnings:?}"
        );
    }

    #[test]
    fn from_config_rejects_misspelled_fix_code_case() {
        let mut config = ProjectConfig::default();
        // `DiagnosticCode::from_str_code` is case-sensitive — a lowercase
        // spelling of a real code is not itself a real code.
        config
            .fix
            .insert("e014".to_owned(), brink_project_config::FixPolicy::Off);

        let (_, warnings) = AnalysisOptions::from_config(&config);

        assert_eq!(warnings.len(), 1, "{warnings:?}");
        assert!(warnings[0].0.contains("e014"), "{warnings:?}");
    }

    #[test]
    fn from_config_accepts_an_error_default_fix_code() {
        let mut config = ProjectConfig::default();
        // Unlike `[lints]`, `[fix]` has no `is_overridable` gate — a code
        // whose default severity is `Error` (E001) is still a real,
        // fix-policy-eligible code.
        assert_eq!(
            brink_ir::DiagnosticCode::E001.severity(),
            brink_ir::Severity::Error
        );
        config
            .fix
            .insert("E001".to_owned(), brink_project_config::FixPolicy::Auto);

        let (_, warnings) = AnalysisOptions::from_config(&config);

        assert!(warnings.is_empty(), "{warnings:?}");
    }

    #[test]
    fn from_config_reports_no_warnings_for_a_valid_fix_code() {
        let mut config = ProjectConfig::default();
        config
            .fix
            .insert("E014".to_owned(), brink_project_config::FixPolicy::Off);

        let (_, warnings) = AnalysisOptions::from_config(&config);

        assert!(warnings.is_empty(), "{warnings:?}");
    }

    #[test]
    fn from_config_rejects_an_unrecognized_bare_preset_name() {
        let config = ProjectConfig {
            conventions: Some("screnplay".to_owned()),
            ..ProjectConfig::default()
        };

        let (options, warnings) = AnalysisOptions::from_config(&config);

        assert_eq!(
            options.conventions, None,
            "an unrecognized preset name must never be carried onto \
             `AnalysisOptions::conventions`"
        );
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].0.contains("screnplay"));
    }

    /// #1720 (the built-in screenplay preset) shipped its authored source
    /// at `std/conventions/screenplay.brink` and added `"screenplay"` to
    /// `BUILTIN_CONVENTION_PRESETS` — this test used to pin the opposite
    /// (rejected-until-shipped) reality, per its own doc comment's promise
    /// to update alongside the registry change. Note this proves only the
    /// *validation* verdict flipped — `options.conventions` being
    /// populated does not by itself mean anything downstream consumes it
    /// yet (no `std::`-module resolution or `fn conventions()`
    /// registration exists, #2080/#1840).
    ///
    /// A #1720 review finding caught the first version of this test
    /// asserting `warnings.is_empty()`: recognizing the name here is
    /// validation-only, and silently accepting it would leave an author
    /// writing `conventions = "screenplay"` with zero diagnostics and zero
    /// behavior (rule 19h's failure mode). `options.conventions` is still
    /// populated (the name is not rejected as unrecognized), but a
    /// not-yet-injectable warning is still surfaced on the same channel.
    #[test]
    fn from_config_accepts_screenplay_preset_name_now_that_it_shipped() {
        let config = ProjectConfig {
            conventions: Some("screenplay".to_owned()),
            ..ProjectConfig::default()
        };

        let (options, warnings) = AnalysisOptions::from_config(&config);

        assert_eq!(options.conventions.as_deref(), Some("screenplay"));
        assert_eq!(warnings.len(), 1, "unexpected warnings: {warnings:?}");
        assert!(warnings[0].0.contains("screenplay"));
        assert!(warnings[0].0.contains("not injectable yet"));
        assert!(warnings[0].0.contains("#2080"));
        assert!(warnings[0].0.contains("#1840"));
    }

    #[test]
    fn from_config_accepts_a_bare_path_shaped_conventions_pointer() {
        let config = ProjectConfig {
            conventions: Some("conventions.brink".to_owned()),
            ..ProjectConfig::default()
        };

        let (options, warnings) = AnalysisOptions::from_config(&config);

        assert!(
            warnings.is_empty(),
            "a path-shaped pointer (`.brink` extension) must never be \
             rejected by the preset-name closed set — that would break the \
             custom-conventions-module case #1844's confinement rule is \
             built around"
        );
        assert_eq!(options.conventions.as_deref(), Some("conventions.brink"));
    }

    #[test]
    fn from_config_accepts_a_directory_path_shaped_conventions_pointer() {
        let config = ProjectConfig {
            conventions: Some("scenes/conventions.brink".to_owned()),
            ..ProjectConfig::default()
        };

        let (options, warnings) = AnalysisOptions::from_config(&config);

        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(
            options.conventions.as_deref(),
            Some("scenes/conventions.brink")
        );
    }

    #[test]
    fn from_config_leaves_conventions_unset_when_absent() {
        let config = ProjectConfig::default();

        let (options, warnings) = AnalysisOptions::from_config(&config);

        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(options.conventions, None);
    }

    /// Issue #2180: `from_config` is only ever handed an already-
    /// reconciled `ProjectConfig` (the deprecated `elements` alias is
    /// resolved into `conventions` by `brink-project-config::parse_str_at`
    /// before this crate ever sees it) — this proves the deprecated-alias
    /// value flows through this layer identically to a native
    /// `conventions`-keyed one.
    #[test]
    fn from_config_carries_a_conventions_value_reconciled_from_the_deprecated_alias() {
        let (config, parse_warnings) =
            brink_project_config::parse_str("[project]\nelements = \"conventions.brink\"\n")
                .expect("deprecated `elements` key must still parse");
        assert_eq!(parse_warnings.len(), 1, "{parse_warnings:?}");

        let (options, warnings) = AnalysisOptions::from_config(&config);

        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(options.conventions.as_deref(), Some("conventions.brink"));
    }

    #[test]
    fn validate_conventions_preset_accepts_a_name_present_in_the_registry() {
        // Exercises the comparison logic itself against an explicit
        // registry literal, decoupled from `BUILTIN_CONVENTION_PRESETS`'s
        // own current contents — proves the check is a real membership
        // test, not a hardcoded "always reject a bare name". Since #1720,
        // production's real constant also contains `"screenplay"` (see
        // `from_config_accepts_screenplay_preset_name_now_that_it_shipped`),
        // but this test's own point survives regardless of what the
        // constant holds.
        assert!(validate_conventions_preset("screenplay", &["screenplay"]).is_ok());
    }

    #[test]
    fn validate_conventions_preset_rejects_a_name_outside_the_registry() {
        assert!(validate_conventions_preset("screnplay", &["screenplay"]).is_err());
    }

    #[test]
    fn apply_lint_overrides_merges_per_code_overrides() {
        let mut options = AnalysisOptions::default();
        let mut overrides = BTreeMap::new();
        overrides.insert("E014".to_owned(), LintLevel::Deny);

        let warnings = options.apply_lint_overrides(&overrides, None);

        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(options.lints.overrides.get("E014"), Some(&LintLevel::Deny));
    }

    #[test]
    fn apply_lint_overrides_sets_deny_warnings() {
        let mut options = AnalysisOptions::default();

        let warnings = options.apply_lint_overrides(&BTreeMap::new(), Some(true));

        assert!(warnings.is_empty(), "{warnings:?}");
        assert!(options.lints.deny_warnings);
    }

    #[test]
    fn apply_lint_overrides_none_deny_warnings_leaves_it_untouched() {
        let mut options = AnalysisOptions::default();
        options.lints.deny_warnings = true;

        options.apply_lint_overrides(&BTreeMap::new(), None);

        assert!(options.lints.deny_warnings);
    }

    #[test]
    fn apply_lint_overrides_rejects_unknown_code() {
        let mut options = AnalysisOptions::default();
        let mut overrides = BTreeMap::new();
        overrides.insert("E9999".to_owned(), LintLevel::Deny);

        let warnings = options.apply_lint_overrides(&overrides, None);

        assert!(options.lints.overrides.is_empty());
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].0.contains("E9999"));
    }

    #[test]
    fn apply_lint_overrides_rejects_non_overridable_code() {
        let mut options = AnalysisOptions::default();
        let mut overrides = BTreeMap::new();
        // E001 is a real code, but its default severity is `Error`, not
        // `Warning` — same non-overridability rule as the file's `[lints]`
        // table (#1160).
        overrides.insert("E001".to_owned(), LintLevel::Deny);

        let warnings = options.apply_lint_overrides(&overrides, None);

        assert!(options.lints.overrides.is_empty());
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].0.contains("E001"));
    }

    #[test]
    fn apply_lint_overrides_wins_over_a_prior_from_config_for_the_same_code() {
        let mut config = ProjectConfig::default();
        config.lints.insert("E014".to_owned(), LintLevel::Deny);
        let (mut options, _) = AnalysisOptions::from_config(&config);
        assert_eq!(options.lints.overrides.get("E014"), Some(&LintLevel::Deny));

        let mut overrides = BTreeMap::new();
        overrides.insert("E014".to_owned(), LintLevel::Allow);
        options.apply_lint_overrides(&overrides, None);

        // The explicit override replaces the file's value for the same
        // code — #1005/#1373's `CLI/API > file` precedence.
        assert_eq!(options.lints.overrides.get("E014"), Some(&LintLevel::Allow));
    }
}

#[cfg(test)]
mod overridability_agreement {
    use super::{AnalysisOptions, LintLevel};
    use brink_ir::DiagnosticCode;
    use std::collections::BTreeMap;

    /// `DiagnosticCode::is_overridable` must agree with the gate that
    /// actually decides — `apply_lint_overrides` — for every code.
    ///
    /// This lives here rather than in `brink-ir` because only this crate can
    /// see both. The `brink-ir`-side test can only state the rule; this one
    /// runs the real thing, which is the difference that matters: the
    /// predicate was wrong for every `Info`-default code (`E189`, the ink
    /// `TODO:` note) and a test comparing it to a restated rule in the same
    /// crate could never have said so.
    #[test]
    fn agrees_with_the_analyzers_own_gate() {
        let mut disagreed = Vec::new();
        for code in DiagnosticCode::ALL {
            let mut options = AnalysisOptions::default();
            let overrides = BTreeMap::from([(code.as_str().to_owned(), LintLevel::Allow)]);
            let warnings = options.apply_lint_overrides(&overrides, None);
            // Accepted <=> it landed in the policy and earned no warning.
            let accepted =
                warnings.is_empty() && options.lints.overrides.contains_key(code.as_str());
            if accepted != code.is_overridable() {
                disagreed.push((code.as_str(), code.is_overridable(), accepted));
            }
        }
        assert!(
            disagreed.is_empty(),
            "is_overridable disagrees with apply_lint_overrides for \
             (code, predicate, analyzer): {disagreed:?}"
        );
    }

    #[test]
    fn the_todo_note_can_be_configured() {
        // Ruled 2026-08-27. E189 is `Info` by default, and an author who
        // does not want their TODO notes reported has no other lever.
        let mut options = AnalysisOptions::default();
        let overrides = BTreeMap::from([("E189".to_owned(), LintLevel::Allow)]);
        let warnings = options.apply_lint_overrides(&overrides, None);
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(options.lints.overrides.get("E189"), Some(&LintLevel::Allow));
        assert!(DiagnosticCode::E189.is_overridable());
    }
}
