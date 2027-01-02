//! WASM bindings for the brink IDE and runtime — the web playground surface.
//!
//! Split by responsibility (issue #651, mechanical — no behavior change):
//! - [`compile`] — stateless compile entrypoints (`compile`, `compile_fragment`,
//!   `compile_ink_json`, `program_checksum`) and the shared `CompileResult`/`DiagnosticJs` wire types.
//! - [`value_marshal`] — `Value`/`Line`/`DebugSnapshot` ↔ JS/JSON marshaling
//!   shared by every stateful surface below.
//! - [`external_binding`] — the ink↔JS external-function call boundary
//!   (`JsHandler`, `RecordingReplayHandler`) and the reentrancy guard.
//! - [`story_runner`] — `StoryRunner`, the Program Explorer wasm surface.
//! - [`speculation`] — `WebSpeculation`, the sandboxed speculative-eval surface.
//! - [`session`] — `WebSession`, the Story Session wasm surface (#370/#387).
//! - [`editor`] — `EditorSession`, the IDE/fmt bridge (document state, IDE
//!   queries, fragment view rebasing/splicing).
//! - [`editor_dto`] — the JSON DTOs `editor`'s IDE queries return.
//! - [`editor_refactor`] — structural-edit JSON builders (rename, move,
//!   extract, delete) shared by `editor`.
//!
//! `pub use` re-exports below keep the wasm-bindgen surface — every
//! `#[wasm_bindgen]` item's name and signature — identical to pre-split
//! `lib.rs`; module extraction is purely an internal file layout change.

/// The capability-stripped main-thread session (`docs/editor-worker-spec.md`
/// §4, W3) — its exported surface is the classifier/project boundary.
mod classifier;
mod compile;
mod editor;
mod editor_dto;
mod editor_refactor;
mod external_binding;
mod intl;
mod perf;
/// The Program Explorer's model now lives at the session layer
/// (decision log 2026-09-04) — re-exported so existing paths keep working.
pub use brink_ide::program_model;
/// Editor session protocol wire shapes (`docs/editor-worker-spec.md` §5) —
/// public: this crate is the shapes' source of truth (spec §5.4).
pub mod protocol;
mod session;
mod speculation;
mod story_runner;
mod value_marshal;

pub use classifier::ClassifierSession;
pub use compile::{compile, compile_fragment, compile_ink_json, program_checksum};
pub use editor::EditorSession;
pub use editor_dto::{diagnostic_registry, token_modifier_names, token_type_names};
pub use intl::{compile_locale, export_xliff, regenerate_xliff};
pub use session::{WebSession, diff_snapshots};
pub use speculation::WebSpeculation;
pub use story_runner::StoryRunner;
