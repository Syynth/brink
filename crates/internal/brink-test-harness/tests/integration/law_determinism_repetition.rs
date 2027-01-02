//! Law: algorithms sitting on top of a `HashMap`/`HashSet` must produce
//! byte-identical output across fresh process-level instances, regardless of
//! that map's per-instance `RandomState` hasher seed (issue #801 — the
//! enforcement follow-up to #795's nondeterministic module-attribution
//! regression, which shipped through an opus build *and* two adversarial
//! reviews before anyone noticed the flake).
//!
//! [`assert_stable_across_fresh_instances`] generalizes the shape of the
//! #795 regression test (`brink_analyzer::modules::tests::
//! single_file_declared_module_self_reference_never_e087`, a 64-iteration
//! loop each building a fresh `SymbolIndex` — i.e. a fresh `HashMap` with a
//! fresh random seed — and asserting the analyzer's output never varies) so
//! future determinism regressions across any crate can reuse it instead of
//! hand-rolling the loop again.
//!
//! A `HashMap`'s iteration order is stable *within* one process for maps
//! built the same way (same `RandomState`, same insertion sequence) but
//! varies *across* fresh instances/processes — which is exactly why a
//! single test run, or even `cargo test` re-run in the same process, can
//! stay green for a HashMap-order bug for a long time before a different
//! process (a different CI shard, a different dev machine, a different
//! build) hits a different seed and flakes. Rebuilding from scratch on every
//! iteration is what actually exercises the order space; running the same
//! built value N times would not.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::fmt::Debug;

use brink_compiler::CompileError;

/// Call `build` `iterations` times — each call must construct its subject
/// from scratch, so a `HashMap` inside it picks a fresh `RandomState` seed
/// every time — and assert every result equals the first. `iterations`
/// should be large enough that an order-dependent bug's odds of hiding by
/// chance are negligible; 64 matches the #795 regression's shape.
///
/// # Panics
///
/// Panics (via `assert_eq!`) on the first iteration whose result differs
/// from the first — carrying the iteration index so a flake is reproducible
/// from the failure message alone.
#[track_caller]
pub fn assert_stable_across_fresh_instances<T, F>(iterations: usize, mut build: F)
where
    T: PartialEq + Debug,
    F: FnMut() -> T,
{
    assert!(iterations >= 2, "need at least 2 iterations to compare");
    let first = build();
    for i in 1..iterations {
        let next = build();
        assert_eq!(
            next, first,
            "output diverged on fresh instance {i} of {iterations} — a \
             HashMap/HashSet iteration order is leaking into this result"
        );
    }
}

/// What the compiler says about three files that include each other.
fn circular_include_messages() -> Vec<String> {
    let files = [
        ("a.ink", "INCLUDE b.ink\n== start ==\nHi\n-> DONE\n"),
        ("b.ink", "INCLUDE c.ink\n"),
        ("c.ink", "INCLUDE a.ink\n"),
    ];
    let read_file = |path: &str| {
        let file = files.iter().find(|(name, _)| *name == path);
        file.map(|(_, text)| (*text).to_owned())
            .ok_or_else(|| std::io::ErrorKind::NotFound.into())
    };
    let Err(CompileError::Diagnostics(errors)) = brink_compiler::compile("a.ink", read_file) else {
        panic!("files that include each other don't compile");
    };
    let message = |error: &brink_compiler::ResolvedDiagnostic| {
        format!("{} {:?} {}", error.path, error.code, error.message)
    };
    errors.iter().map(message).collect()
}

/// The order of the errors about an include cycle once came from a `HashMap`
/// (#801).
#[test]
fn circular_include_messages_are_stable_across_fresh_projects() {
    let messages = circular_include_messages();
    assert_eq!(messages.len(), 3, "{messages:?}");
    assert_stable_across_fresh_instances(64, circular_include_messages);
}
