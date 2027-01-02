//! What a program was told by its own flags or options.

use std::collections::BTreeMap;

use brink_analyzer::{ExternalCheckSeverity, SemanticTypeDiagnosticSeverity};
use brink_ir::HostManifest;
use brink_project_config::{ConfigWarning, Dialect, LintLevel, TypePolicy};

use crate::AnalysisOptions;

/// What a program was told by its own flags or options. A field that is `None`,
/// or a code that isn't in `lints`, leaves it to `brink.toml`.
///
/// How strict a run is can be said here, and wins over `brink.toml`. What the
/// story means, `dialect` and `types`, has to match a `brink.toml` that is there
/// (#1005, revised 2027-01-02).
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct OptionOverrides {
    /// An explicit dialect (e.g. the CLI `--dialect` flag), if the caller set
    /// one.
    pub dialect: Option<Dialect>,
    /// An explicit type policy (e.g. the CLI `--types` flag), if set.
    pub types: Option<TypePolicy>,
    /// Explicit per-code lint-level overrides (e.g. the CLI's repeatable
    /// `--deny`/`--warn`/`--allow <CODE>` flags, issue #1373), keyed by the
    /// diagnostic code's string form. Always wins over the same code in a
    /// discovered `brink.toml`'s `[lints]` table — folded in by
    /// [`Self::apply_to`], which validates each code
    /// the same way the file's table is validated (#1160: only codes whose
    /// *default* severity is `Warning` are overridable).
    pub lints: BTreeMap<String, LintLevel>,
    /// An explicit `deny-warnings` (e.g. the CLI's `-D warnings` flag), if
    /// set. `None` means "the caller has no explicit value," same as
    /// `dialect`/`types`.
    pub deny_warnings: Option<bool>,
    /// D6 (`docs/debugger-spec.md` §1.2/§2, issue #3184): the CLI's
    /// explicit `--debug-info` flag. Unlike `dialect`/`types`/
    /// `deny_warnings`, this is a plain `bool` rather than `Option<bool>` —
    /// there is no `brink.toml` project-file spelling for it to defer to
    /// (the ship-policy ruling scopes this to mount-time compiles only), so
    /// there is no "caller didn't say" case to distinguish from "caller
    /// said off." `false` (the `Default`) never turns the section on.
    pub debug_info: bool,
    /// Where the host manifest comes from (#1784; decision log 2026-10-09):
    /// the file `brink.toml` names, by default, or one the caller registers
    /// — which wins — or none at all, for a mount that is not a tooling
    /// mount.
    pub host_manifest: ManifestSource,
    /// How bad it is when a story doesn't fit the host manifest.
    pub external_check: Option<ExternalCheckSeverity>,
    /// Whether an unknown semantic type is an error without a host manifest.
    pub semantic_type_check: Option<SemanticTypeDiagnosticSeverity>,
}

impl OptionOverrides {
    /// Put these on top of `options`, which has the values from `brink.toml`.
    /// Returns a warning for each one that has no effect.
    ///
    /// Every [`ManifestSource`] but [`Registered`](ManifestSource::Registered)
    /// leaves the manifest alone: [`Settings`](crate::Settings) uses them to
    /// choose whether to load one.
    pub fn apply_to(&self, options: &mut AnalysisOptions) -> Vec<ConfigWarning> {
        if let Some(dialect) = self.dialect {
            options.dialect = dialect;
        }
        if let Some(types) = self.types {
            options.types = Some(types);
        }
        if let ManifestSource::Registered(manifest) = &self.host_manifest {
            options.host_manifest = Some(manifest.clone());
        }
        options.external_check = self.external_check.unwrap_or(options.external_check);
        let semantic_type_check = self.semantic_type_check;
        options.semantic_type_check = semantic_type_check.unwrap_or(options.semantic_type_check);
        options.emit_debug_info = self.debug_info;
        options.apply_lint_overrides(&self.lints, self.deny_warnings)
    }
}

/// Where a program takes the host manifest from.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum ManifestSource {
    /// The file `brink.toml`'s `[host] manifest` names, read through the
    /// same tree as the sources. Named but unreadable or malformed is an
    /// error: a build must not quietly stop enforcing
    /// what the manifest gates (E164/E165, externals).
    #[default]
    FromConfig,
    /// The same, but going on without one that can't be loaded, for a program to
    /// write in: the host may be about to write the file again (decision log
    /// 2026-10-09). [`Settings::host_manifest_error`] says what is wrong.
    ///
    /// [`Settings::host_manifest_error`]: crate::Settings::host_manifest_error
    FromConfigIfLoadable,
    /// A manifest the caller registered through an API — it wins over the
    /// file, which is then not read at all ("explicit API wins").
    Registered(HostManifest),
    /// Do not load one. For mounts the manifest is not meant for: the
    /// manifest is tooling-only, "never the runtime" (decision log, Track
    /// B), so a game loading its story (`bevy-brink`) has no use for it,
    /// and its asset tree need not hold the file.
    NotLoaded,
}
