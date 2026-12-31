//! How serious each diagnostic is, once the project's `[lints]` are applied.

use std::collections::BTreeMap;

use brink_project_config::LintLevel;

/// The resolved `[lints]` policy (issue #1160): per-code severity overrides
/// plus the blanket `deny-warnings` flag. Bundled as its own small,
/// cheaply-`PartialEq`-comparable value — rather than as two loose scalars —
/// so `brink-db`'s severity-partitioning call sites can share one narrow
/// salsa projection the same way [`TypePolicy`] already does (see
/// `brink-db`'s `type_mode_query`/`lint_policy_query` doc comments for the
/// cutoff argument).
///
/// This is the `AnalysisOptions::lints` field's type — resolved once, at
/// `Project::load` (via `AnalysisOptions::apply_project_config`), never
/// re-derived at a call site (#1160's "apply it at the ONE point" mandate).
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct LintPolicy {
    /// Per-code overrides, keyed by the diagnostic code's string form
    /// (`DiagnosticCode::as_str`, e.g. `"E063"`). Only ever consulted for
    /// codes whose *default* severity ([`brink_ir::DiagnosticCode::severity`])
    /// is `Warning` — see [`effective_severity`]'s doc comment for why a
    /// hard-error-by-default code is never even looked up here.
    pub overrides: BTreeMap<String, LintLevel>,
    /// `[lints] deny-warnings = true`: promote every diagnostic that would
    /// otherwise resolve to `Warning` up to `Error` (the `-D warnings`
    /// equivalent). A code with an explicit [`Self::overrides`] entry is
    /// unaffected by this flag — `Deny` is `Error` either way, and `Allow`
    /// is specifically the "stay `Warning` even under `deny-warnings`" knob.
    pub deny_warnings: bool,
}

/// The severity a diagnostic code should actually be reported at, given the
/// project's resolved `[lints]` policy — the single seam
/// every diagnostic-partitioning site must call instead of the raw
/// [`brink_ir::DiagnosticCode::severity`] default.
///
/// Resolution order:
///
/// 1. **Hard-error exemption** (issue #1160): if the base severity is
///    already `Error` AND the code is not a **compat-deny** tier member
///    (issue #3373, RULED 2026-09-01 — [`brink_ir::DiagnosticCode::is_compat_deny`]),
///    `lints` is never consulted — a code that is a hard error by default
///    can never be downgraded by `[lints]`. This is the "conservative
///    overridable set" #1160 asks for: rather than inventing a policy for
///    which `Error`-default codes are "safe" to relax, none of them are
///    reachable through this table at all. Everything else (a `Warning`-base
///    code, an `Info`/`Hint`-base one since issue #1674, or an
///    `Error`-base **compat-deny** member since issue #3373) *is* reachable;
///    the exemption is specifically about an `Error`-default code that is
///    NOT a compat-deny member.
/// 2. **`[lints]` per-code override**: `Deny` → `Error`; `Allow` → `None`,
///    the diagnostic is SUPPRESSED and callers must drop it (#3173);
///    `Info`/`Hint` (issue #1162) →
///    `Severity::Info`/`Severity::Hint`, also immune to step 3 — an author
///    who deliberately down-leveled a code to an advisory tier does not want
///    `deny-warnings` escalating it back past `Warning`, the same reasoning
///    `Allow`'s immunity already rests on; `Warn` → `Severity::Warning`
///    unconditionally (an explicit ask to promote an `Info`/`Hint`-base code
///    up a tier, or to restate a `Warning`-base code's own default).
/// 3. **`deny-warnings`**: *no* override, resolving to the base severity —
///    becomes `Error` if that base is `Warning` and `lints.deny_warnings` is
///    set (the `-D warnings` equivalent); an `Info`/`Hint`-base code with no
///    override is never touched by `deny-warnings` (issue #1674: the
///    default-`Info` `E157`'s whole point is staying quiet until an author
///    opts it up through `[lints]` — `deny-warnings` alone must not do that
///    for them).
///
/// Returns `None` when `[lints]` sets the code to `allow` — the diagnostic
/// is suppressed and the caller must not report it.
///
/// The `Option` is the point (#3173). Until it existed this returned the
/// code's BASE severity for `allow`, because `Severity` has no suppressed
/// variant — so `allow` silently did nothing at all, in the CLI, the LSP
/// and the studio alike, and it is the only level that turns a diagnostic
/// off. A predicate beside this function would have fixed the symptom
/// while leaving the cause: that a consumer can ask for a severity and
/// never learn the diagnostic should not exist.
#[must_use]
pub fn effective_severity(
    code: brink_ir::DiagnosticCode,
    lints: &LintPolicy,
) -> Option<brink_ir::Severity> {
    let base = code.severity();

    if base == brink_ir::Severity::Error && !code.is_compat_deny() {
        // A hard error is never suppressible — `validate_lint_code` refuses
        // an override for it in the first place, so reaching this with an
        // `allow` in hand means the override was already rejected upstream.
        // The one exception is the compat-deny tier (#3373, RULED
        // 2026-09-01): those codes fall through to the same `[lints]`
        // lookup every `Warning`/`Info`/`Hint`-base code already uses below.
        return Some(base);
    }

    // The "candidate" severity before `deny-warnings` gets a look: an
    // explicit `Deny`/`Allow`/`Info`/`Hint` override resolves (and returns)
    // immediately, same as before #1674 — none of those four are ever
    // touched by `deny-warnings` (`Allow`/`Info`/`Hint` are deliberate
    // downgrades immune to it by design; `Deny` is already `Error`).
    // `Warn`/unset both fall through to the shared `deny-warnings` check
    // below — byte-identical to the pre-#1674 `Warning`-base-only version
    // of this function when `base == Warning` (see this module's
    // `info_base_code_*` tests for the new `Info`/`Hint`-base behavior this
    // generalization adds).
    let candidate = match lints.overrides.get(code.as_str()) {
        Some(LintLevel::Deny) => return Some(brink_ir::Severity::Error),
        Some(LintLevel::Allow) => return None,
        Some(LintLevel::Info) => return Some(brink_ir::Severity::Info),
        Some(LintLevel::Hint) => return Some(brink_ir::Severity::Hint),
        // An explicit `warn` always means "Warning", regardless of the
        // code's own base — the one case where the override outranks a
        // non-`Warning` base.
        Some(LintLevel::Warn) => brink_ir::Severity::Warning,
        None => base,
    };

    Some(
        if candidate == brink_ir::Severity::Warning && lints.deny_warnings {
            brink_ir::Severity::Error
        } else {
            candidate
        },
    )
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use brink_ir::DiagnosticCode;
    use brink_project_config::LintLevel;

    use super::{LintPolicy, effective_severity};

    // ── effective_severity ──────────────────────────────────────────

    /// Only the strict typing checks report `E063`, so nothing about the
    /// project's settings can make it less than an error.
    #[test]
    fn e063_is_an_error_whatever_the_lints_say() {
        for level in [LintLevel::Allow, LintLevel::Warn, LintLevel::Info] {
            let lints = LintPolicy {
                overrides: BTreeMap::from([("E063".to_owned(), level)]),
                deny_warnings: false,
            };
            assert_eq!(
                effective_severity(DiagnosticCode::E063, &lints),
                Some(brink_ir::Severity::Error)
            );
        }
    }

    // ── effective_severity: [lints] (issue #1160) ───────────────────

    #[test]
    fn absent_lints_table_is_byte_identical_to_default_severity() {
        // An empty `LintPolicy` must match `DiagnosticCode::severity()`
        // exactly.
        for code in DiagnosticCode::ALL {
            assert_eq!(
                effective_severity(*code, &LintPolicy::default()),
                Some(code.severity()),
                "{code:?}"
            );
        }
    }

    #[test]
    fn lint_override_deny_relevels_a_warning_code_to_error() {
        // E014 defaults to Warning.
        assert_eq!(DiagnosticCode::E014.severity(), brink_ir::Severity::Warning);
        let lints = LintPolicy {
            overrides: BTreeMap::from([("E014".to_owned(), LintLevel::Deny)]),
            deny_warnings: false,
        };
        assert_eq!(
            effective_severity(DiagnosticCode::E014, &lints),
            Some(brink_ir::Severity::Error)
        );
    }

    #[test]
    fn lint_override_allow_suppresses_a_warning_code() {
        // Was `..._keeps_a_warning_code_at_warning`, asserting that `allow`
        // left the severity alone — which is what `allow` did, and was the
        // bug (#3173). `allow` is the only level that turns a diagnostic
        // off; a test named for the broken behaviour is how it survived.
        let lints = LintPolicy {
            overrides: BTreeMap::from([("E014".to_owned(), LintLevel::Allow)]),
            deny_warnings: false,
        };
        assert_eq!(effective_severity(DiagnosticCode::E014, &lints), None);
    }

    // ── effective_severity: [lints] info/hint tier (issue #1162) ────

    #[test]
    fn lint_override_info_relevels_a_warning_code_to_info() {
        let lints = LintPolicy {
            overrides: BTreeMap::from([("E014".to_owned(), LintLevel::Info)]),
            deny_warnings: false,
        };
        assert_eq!(
            effective_severity(DiagnosticCode::E014, &lints),
            Some(brink_ir::Severity::Info)
        );
    }

    #[test]
    fn lint_override_hint_relevels_a_warning_code_to_hint() {
        let lints = LintPolicy {
            overrides: BTreeMap::from([("E014".to_owned(), LintLevel::Hint)]),
            deny_warnings: false,
        };
        assert_eq!(
            effective_severity(DiagnosticCode::E014, &lints),
            Some(brink_ir::Severity::Hint)
        );
    }

    #[test]
    fn deny_warnings_does_not_touch_an_info_or_hint_override() {
        // Like `Allow`, `Info`/`Hint` are deliberate downgrades and must stay
        // immune to `deny-warnings` — escalating them back up would defeat
        // the point of setting them.
        let lints_info = LintPolicy {
            overrides: BTreeMap::from([("E014".to_owned(), LintLevel::Info)]),
            deny_warnings: true,
        };
        assert_eq!(
            effective_severity(DiagnosticCode::E014, &lints_info),
            Some(brink_ir::Severity::Info)
        );
        let lints_hint = LintPolicy {
            overrides: BTreeMap::from([("E014".to_owned(), LintLevel::Hint)]),
            deny_warnings: true,
        };
        assert_eq!(
            effective_severity(DiagnosticCode::E014, &lints_hint),
            Some(brink_ir::Severity::Hint)
        );
    }

    #[test]
    fn hard_error_code_is_never_downgraded_to_info_or_hint() {
        // Same hard-error exemption as `Allow`/`Deny` — a code that is Error
        // by default is never even looked up in `[lints]`.
        assert_eq!(DiagnosticCode::E025.severity(), brink_ir::Severity::Error);
        let lints = LintPolicy {
            overrides: BTreeMap::from([("E025".to_owned(), LintLevel::Hint)]),
            deny_warnings: false,
        };
        assert_eq!(
            effective_severity(DiagnosticCode::E025, &lints),
            Some(brink_ir::Severity::Error)
        );
    }

    #[test]
    fn deny_warnings_promotes_unconfigured_warning_codes_to_error() {
        let lints = LintPolicy {
            overrides: BTreeMap::new(),
            deny_warnings: true,
        };
        assert_eq!(
            effective_severity(DiagnosticCode::E014, &lints),
            Some(brink_ir::Severity::Error)
        );
        assert_eq!(
            effective_severity(DiagnosticCode::E022, &lints),
            Some(brink_ir::Severity::Error)
        );
    }

    #[test]
    fn deny_warnings_cannot_resurrect_an_allowed_code() {
        // `allow` was always described as immune to `deny-warnings`; now
        // that it suppresses, immunity means the code stays GONE rather
        // than staying at Warning. `-D warnings` must not promote a
        // diagnostic the project switched off.
        let lints = LintPolicy {
            overrides: BTreeMap::from([("E014".to_owned(), LintLevel::Allow)]),
            deny_warnings: true,
        };
        assert_eq!(effective_severity(DiagnosticCode::E014, &lints), None);
    }

    #[test]
    fn hard_error_code_is_never_downgraded_by_lints_or_deny_warnings() {
        // E025 (unresolved reference) defaults to Error and is not in the
        // Warning set — [lints] must never be consulted for it at all,
        // regardless of what a (nonsensical) override or deny-warnings say.
        assert_eq!(DiagnosticCode::E025.severity(), brink_ir::Severity::Error);
        let lints = LintPolicy {
            overrides: BTreeMap::from([("E025".to_owned(), LintLevel::Allow)]),
            deny_warnings: false,
        };
        assert_eq!(
            effective_severity(DiagnosticCode::E025, &lints),
            Some(brink_ir::Severity::Error)
        );
    }

    #[test]
    fn deny_override_wins_even_without_deny_warnings() {
        let lints = LintPolicy {
            overrides: BTreeMap::from([("E014".to_owned(), LintLevel::Deny)]),
            deny_warnings: false,
        };
        assert_eq!(
            effective_severity(DiagnosticCode::E014, &lints),
            Some(brink_ir::Severity::Error)
        );
    }

    /// Regression pin for the #1674 refactor: an *explicit* `[lints] E014 =
    /// "warn"` on a `Warning`-base code must still be escalated by
    /// `deny-warnings`, exactly like an unconfigured code (the pre-#1674
    /// implementation grouped `Some(Warn) | None` under one `if
    /// deny_warnings {Error} else {Warning}` arm — the generalized version
    /// must reach the same answer via its `candidate == Warning &&
    /// deny_warnings` check).
    #[test]
    fn explicit_warn_override_is_still_escalated_by_deny_warnings() {
        let lints = LintPolicy {
            overrides: BTreeMap::from([("E014".to_owned(), LintLevel::Warn)]),
            deny_warnings: true,
        };
        assert_eq!(
            effective_severity(DiagnosticCode::E014, &lints),
            Some(brink_ir::Severity::Error)
        );
    }

    // ── effective_severity: Info/Hint-base codes (issue #1674) ──────
    //
    // `E157` is the first code whose *default* severity is `Info` rather
    // than `Warning` — these pin the generalized `effective_severity`/
    // `validate_lint_code` behavior for that base, alongside the
    // `Warning`-base regression coverage above (proving the widened
    // resolution order reaches the byte-identical answer for every
    // pre-#1674 case).

    #[test]
    fn info_base_code_defaults_to_info_with_no_lints() {
        assert_eq!(
            DiagnosticCode::E157.severity(),
            brink_ir::Severity::Info,
            "E157 is the off/info-by-default lint issue #1674 rules for"
        );
        assert_eq!(
            effective_severity(DiagnosticCode::E157, &LintPolicy::default()),
            Some(brink_ir::Severity::Info)
        );
    }

    #[test]
    fn info_base_code_is_immune_to_deny_warnings_when_unconfigured() {
        // The whole point of defaulting to `Info`: a project that never
        // touches `[lints]` for E157 must not have `deny-warnings` promote
        // it to `Error` behind the author's back.
        let lints = LintPolicy {
            overrides: BTreeMap::new(),
            deny_warnings: true,
        };
        assert_eq!(
            effective_severity(DiagnosticCode::E157, &lints),
            Some(brink_ir::Severity::Info)
        );
    }

    #[test]
    fn info_base_code_can_be_raised_to_warn_via_lints() {
        let lints = LintPolicy {
            overrides: BTreeMap::from([("E157".to_owned(), LintLevel::Warn)]),
            deny_warnings: false,
        };
        assert_eq!(
            effective_severity(DiagnosticCode::E157, &lints),
            Some(brink_ir::Severity::Warning)
        );
    }

    #[test]
    fn info_base_code_raised_to_warn_is_then_escalated_by_deny_warnings() {
        let lints = LintPolicy {
            overrides: BTreeMap::from([("E157".to_owned(), LintLevel::Warn)]),
            deny_warnings: true,
        };
        assert_eq!(
            effective_severity(DiagnosticCode::E157, &lints),
            Some(brink_ir::Severity::Error)
        );
    }

    #[test]
    fn info_base_code_can_be_denied_straight_to_error() {
        let lints = LintPolicy {
            overrides: BTreeMap::from([("E157".to_owned(), LintLevel::Deny)]),
            deny_warnings: false,
        };
        assert_eq!(
            effective_severity(DiagnosticCode::E157, &lints),
            Some(brink_ir::Severity::Error)
        );
    }

    #[test]
    fn info_base_code_can_be_downleveled_to_hint() {
        let lints = LintPolicy {
            overrides: BTreeMap::from([("E157".to_owned(), LintLevel::Hint)]),
            deny_warnings: true,
        };
        assert_eq!(
            effective_severity(DiagnosticCode::E157, &lints),
            Some(brink_ir::Severity::Hint),
            "an explicit Hint downgrade must stay immune to deny-warnings too"
        );
    }

    #[test]
    fn allow_suppresses_an_info_base_code_too() {
        // Was `info_base_code_allow_override_is_a_no_op` — the name said
        // outright that `allow` did nothing, and asserted it. An advisory
        // code is exactly the kind an author switches off (E189, the ink
        // TODO note, is the same tier).
        let lints = LintPolicy {
            overrides: BTreeMap::from([("E157".to_owned(), LintLevel::Allow)]),
            deny_warnings: true,
        };
        assert_eq!(
            effective_severity(DiagnosticCode::E157, &lints),
            None,
            "an Info-base code set to allow is suppressed, not left at Info"
        );
    }

    // ── effective_severity: compat-deny tier (issue #3373) ──────────
    //
    // `E194` is `Error`-default (matches inklecate's own rejection) yet
    // `[lints]`-overridable — the one exception to the hard-error exemption
    // above. These pin that `effective_severity` actually reaches the
    // `[lints]` lookup for it, mirroring the `Warning`/`Info`-base coverage
    // above rather than trusting `is_overridable`/`validate_lint_code`
    // alone to prove it end to end.

    #[test]
    fn compat_deny_code_defaults_to_error_with_no_lints() {
        assert_eq!(
            DiagnosticCode::E194.severity(),
            brink_ir::Severity::Error,
            "the compat-deny tier keeps inklecate's own rejection as the default"
        );
        assert_eq!(
            effective_severity(DiagnosticCode::E194, &LintPolicy::default()),
            Some(brink_ir::Severity::Error)
        );
    }

    #[test]
    fn compat_deny_code_can_be_downleveled_to_warn() {
        let lints = LintPolicy {
            overrides: BTreeMap::from([("E194".to_owned(), LintLevel::Warn)]),
            deny_warnings: false,
        };
        assert_eq!(
            effective_severity(DiagnosticCode::E194, &lints),
            Some(brink_ir::Severity::Warning)
        );
    }

    #[test]
    fn compat_deny_code_can_be_downleveled_all_the_way_to_allow() {
        // The ruling's own wording: "we should allow it to be turned off if
        // the user wants, it's annoying" — `allow` must suppress it, not
        // merely warn it down.
        let lints = LintPolicy {
            overrides: BTreeMap::from([("E194".to_owned(), LintLevel::Allow)]),
            deny_warnings: false,
        };
        assert_eq!(
            effective_severity(DiagnosticCode::E194, &lints),
            None,
            "allow must suppress a compat-deny code entirely"
        );
    }

    #[test]
    fn compat_deny_code_downleveled_to_warn_is_still_escalated_by_deny_warnings() {
        let lints = LintPolicy {
            overrides: BTreeMap::from([("E194".to_owned(), LintLevel::Warn)]),
            deny_warnings: true,
        };
        assert_eq!(
            effective_severity(DiagnosticCode::E194, &lints),
            Some(brink_ir::Severity::Error)
        );
    }

    #[test]
    fn compat_deny_code_is_immune_to_deny_warnings_when_unconfigured() {
        // Unconfigured, it is already `Error` — `deny-warnings` promoting
        // `Warning` bases must not somehow read as "also re-derive this
        // one", since it was never `Warning` to begin with.
        let lints = LintPolicy {
            overrides: BTreeMap::new(),
            deny_warnings: true,
        };
        assert_eq!(
            effective_severity(DiagnosticCode::E194, &lints),
            Some(brink_ir::Severity::Error)
        );
    }
}
