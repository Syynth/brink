//! `brink ide` — scriptable brink-ide queries and refactors (epic #289).
//!
//! The project loader + name/`--at` addressing + output framework; the
//! read-queries `def`, `references`, `symbols`, `unused`, `check`, `hover`,
//! `signature`, `graph` (story flow → text/JSON/DOT), `lines`, and `actions`
//! (code actions at a cursor); and the mutations — `rename`, `move-file`
//! (with `INCLUDE` rewriting), and `refactor *` (sort / reorder / move-stitch /
//! promote / demote / convert-line). Every mutation shares the same modes:
//! preview (default) / `--patch [FILE]` / `--write`, safe-by-default against
//! newly-introduced diagnostics (`--unsafe` overrides). The CLI drives the same
//! `brink-ide` engine the LSP and studio use, over the project that `brink compile`
//! would compile. See `docs/cli-ide-inventory.md`.
//!
//! Split into `commands` (the arg/command types + `run()` dispatch),
//! `handlers` (the per-command `run_xxx` functions and their mutation
//! pipeline), and `project` (the `Project`/`Loc` support types: loading,
//! resolving, diagnostics, edit application) and `baseline` (the project in a git
//! revision).

mod baseline;
mod commands;
mod handlers;
pub(crate) mod project;

pub use commands::{IdeCommand, run};
