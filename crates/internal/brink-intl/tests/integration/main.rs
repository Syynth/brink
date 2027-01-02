//! This crate's integration tests, compiled as one test binary (`--test
//! integration`) instead of one per file: each file under `tests/` used to
//! link its own copy of the crate's whole dependency graph. See
//! docs/decision-log.md, "Integration tests consolidate into one test
//! binary per crate". A file here that this list does not declare never
//! compiles; `scripts/check-integration-tests.mjs` fails on one.

mod compile_locale;
mod dropped_tags;
mod export_lines;
mod json_roundtrip;
mod regenerate;
mod regenerate_snapshots;
mod rename_identity;
mod slot_validation;
mod split_lines;
mod xliff_roundtrip;
