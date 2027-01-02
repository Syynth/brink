//! Which checks run on a file.
//!
//! The analyzer's passes read [`Checks`] and nothing else to decide this. They
//! never ask what language a file is in, or what `dialect` is set to
//! (docs/decision-log.md, "Shared compiler passes can't know which language
//! they are looking at").

use brink_ir::HostManifest;

use crate::{ExternalCheckSeverity, SemanticTypeDiagnosticSeverity};

/// A switch for each group of checks that doesn't run on every file.
///
/// There is no `Default`, and `brink-db`'s `checks_for` writes out every field,
/// so a new switch doesn't compile until each rule set has a value for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each one is an independent switch, and any combination is valid"
)]
pub struct Checks {
    /// Reject the syntax brink adds to ink (`E051`).
    pub reject_extensions: bool,
    /// What an annotation says (`E061`).
    pub annotations: bool,
    /// Struct and map literals, and struct names (`E084`, `E106`, `E138`,
    /// `E188`).
    pub literals: bool,
    /// Making a function value with `#fn`, and passing part of a value by
    /// `ref` (`E079`, `E080`, `E081`, `E097`).
    pub function_values: bool,
    /// Making a function value by writing the function's bare name (`E080`).
    pub bare_function_names: bool,
    /// Names the language keeps for itself (`E113`).
    pub reserved_names: bool,
    /// What a function or flow does: the `effects` annotation, `await`
    /// conditions, and callbacks (`E102`, `E103`, `E105`, `E108`, `E109`,
    /// `E119`).
    pub effects: bool,
    /// Two modules may declare the same name. When this is off for either
    /// file, the second one is a duplicate (`E022`, `E023`, `E026`).
    pub names_per_module: bool,
    /// A name may only stand for one kind of thing, as in ink (`E206`).
    pub one_kind_per_name: bool,
    /// The strict typing checks.
    pub strict_types: StrictTypes,
    /// What the messages call things.
    pub words: Words,
}

/// What an author writes for the things that messages name. It is only for
/// wording: nothing may decide what to check from it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Words {
    /// A knot: `flow` in `.brink`.
    pub knot: &'static str,
    /// The keyword that declares a temp: `let` in `.brink`.
    pub temp: &'static str,
}

impl Words {
    /// `.ink`.
    pub const INK: Self = Self {
        knot: "knot",
        temp: "temp",
    };
    /// `.brink`.
    pub const NATIVE: Self = Self {
        knot: "flow",
        temp: "let",
    };
}

/// Whether the strict typing checks run on a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StrictTypes {
    Off,
    On,
    /// The settings turn them on, but this file can't have them (`E064`).
    Unavailable,
}

/// What the whole project says about its host: the functions and types the
/// engine provides, and how seriously to take a mismatch.
#[derive(Debug, Clone, Copy, Default)]
pub struct HostChecks<'a> {
    /// The registered host-capability manifest, if any.
    pub manifest: Option<&'a HostManifest>,
    /// Severity policy for manifest-driven external diagnostics.
    pub external_check: ExternalCheckSeverity,
    /// Severity policy for unknown-semantic-type diagnostics (`E040`).
    pub semantic_type_check: SemanticTypeDiagnosticSeverity,
}
