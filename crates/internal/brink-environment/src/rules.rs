//! Which checks a file gets. This is the one place that turns a file's
//! language and the project's settings into [`Checks`].

use brink_analyzer::{Checks, StrictTypes, Words};
use brink_project_config::{Dialect, TypePolicy};

use crate::AnalysisOptions;

/// The three sets of rules a file can follow.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuleSet {
    /// `.ink` with `dialect = "strict-ink"`: only what Inkle's ink has.
    StrictInk,
    /// `.ink` with `dialect = "brink"`: ink plus brink's additions.
    ExtendedInk,
    /// `.brink`.
    Native,
}

impl RuleSet {
    /// The rules for an `.ink` file.
    #[must_use]
    pub fn for_ink(dialect: Dialect) -> Self {
        match dialect {
            Dialect::StrictInk => Self::StrictInk,
            Dialect::Brink => Self::ExtendedInk,
        }
    }
}

/// THE `types`-default resolution function (issue #1127, decision-log
/// 2026-07-19 "Typing posture ruled"). An explicit `types = …` — a CLI
/// `--types` flag, a `brink.toml` `[project] types` key, an editor/LSP API
/// call — always wins. When the project never says, the default is keyed on
/// the dialect:
///
/// - `Dialect::Brink` → **`Strict`** (the flip: the new surfaces are
///   designed under the strict doctrine; gradual remains an opt-out knob);
/// - `Dialect::StrictInk` → **`Gradual`**, forever (the oracle corpus is
///   anchored to it — byte-identity preserved by construction).
///
/// Every mount resolves through this one function (usually via
/// `AnalysisOptions::type_policy`); no other code may invent a `types`
/// default.
#[must_use]
pub fn resolve_type_policy(dialect: Dialect, explicit: Option<TypePolicy>) -> TypePolicy {
    explicit.unwrap_or(match dialect {
        Dialect::Brink => TypePolicy::Strict,
        Dialect::StrictInk => TypePolicy::Gradual,
    })
}

/// The one place that decides which checks a rule set gets.
#[must_use]
pub fn checks_for(rules: RuleSet, opts: &AnalysisOptions) -> Checks {
    let strict = opts.type_policy() == TypePolicy::Strict;
    match rules {
        RuleSet::StrictInk => Checks {
            reject_extensions: true,
            // `E051` already rejects an annotation or a literal as a whole.
            annotations: false,
            literals: false,
            function_values: false,
            bare_function_names: false,
            reserved_names: false,
            effects: false,
            names_per_module: false,
            one_kind_per_name: true,
            words: Words::INK,
            strict_types: if strict {
                StrictTypes::Unavailable
            } else {
                StrictTypes::Off
            },
        },
        RuleSet::ExtendedInk => Checks {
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
            strict_types: if strict {
                StrictTypes::On
            } else {
                StrictTypes::Off
            },
        },
        // `dialect` and `types` are settings for `.ink`, so nothing here
        // reads them.
        RuleSet::Native => Checks {
            reject_extensions: false,
            annotations: true,
            literals: true,
            // `.brink` has no way to write either one.
            function_values: false,
            bare_function_names: true,
            reserved_names: true,
            effects: true,
            names_per_module: true,
            one_kind_per_name: false,
            words: Words::NATIVE,
            strict_types: StrictTypes::On,
        },
    }
}

#[cfg(test)]
mod tests {
    use brink_analyzer::{Checks, StrictTypes, test_support};
    use brink_project_config::{Dialect, TypePolicy};

    use super::{RuleSet, checks_for, resolve_type_policy};
    use crate::AnalysisOptions;

    /// The analyzer's own tests can't use [`checks_for`], so they have a copy
    /// of each row. The copies have to stay true.
    #[test]
    fn the_analyzers_test_rows_match_the_table() {
        let row = |rules, dialect, types| {
            let opts = AnalysisOptions {
                dialect,
                types,
                ..AnalysisOptions::default()
            };
            checks_for(rules, &opts)
        };
        let strict_ink = |types| row(RuleSet::StrictInk, Dialect::StrictInk, types);
        assert_eq!(strict_ink(None), test_support::STRICT_INK);
        assert_eq!(
            strict_ink(Some(TypePolicy::Strict)),
            Checks {
                strict_types: StrictTypes::Unavailable,
                ..test_support::STRICT_INK
            }
        );
        let extended_ink = |types| row(RuleSet::ExtendedInk, Dialect::Brink, types);
        assert_eq!(extended_ink(None), test_support::EXTENDED_INK);
        assert_eq!(
            extended_ink(Some(TypePolicy::Gradual)),
            test_support::GRADUAL_EXTENDED_INK
        );
        // `dialect` and `types` are settings for `.ink`, so no value of them
        // changes this row.
        for dialect in [Dialect::StrictInk, Dialect::Brink] {
            for types in [None, Some(TypePolicy::Gradual), Some(TypePolicy::Strict)] {
                assert_eq!(
                    row(RuleSet::Native, dialect, types),
                    test_support::NATIVE,
                    "dialect = {dialect:?}, types = {types:?}"
                );
            }
        }
    }

    #[test]
    fn resolve_brink_implicit_defaults_strict() {
        assert_eq!(
            resolve_type_policy(Dialect::Brink, None),
            TypePolicy::Strict
        );
    }

    #[test]
    fn resolve_strict_ink_implicit_defaults_gradual() {
        assert_eq!(
            resolve_type_policy(Dialect::StrictInk, None),
            TypePolicy::Gradual
        );
    }

    #[test]
    fn resolve_brink_explicit_gradual_wins() {
        assert_eq!(
            resolve_type_policy(Dialect::Brink, Some(TypePolicy::Gradual)),
            TypePolicy::Gradual
        );
    }

    #[test]
    fn resolve_brink_explicit_strict_stays_strict() {
        assert_eq!(
            resolve_type_policy(Dialect::Brink, Some(TypePolicy::Strict)),
            TypePolicy::Strict
        );
    }

    #[test]
    fn resolve_strict_ink_explicit_gradual_stays_gradual() {
        assert_eq!(
            resolve_type_policy(Dialect::StrictInk, Some(TypePolicy::Gradual)),
            TypePolicy::Gradual
        );
    }

    #[test]
    fn resolve_strict_ink_explicit_strict_wins() {
        // The E064 config error is downstream (`unavailable_error`); resolution
        // itself honors the explicit request.
        assert_eq!(
            resolve_type_policy(Dialect::StrictInk, Some(TypePolicy::Strict)),
            TypePolicy::Strict
        );
    }
}
