//! Issue #2092 end to end: the built-in screenplay preset's `heading`
//! handler calls the `scene_entered(title, slug)` host extern.
//!
//! Before this issue, `std/conventions/screenplay.brink`'s `heading`
//! handler could only emit plain display text — there was no extern for it
//! to notify a host engine (e.g. `bevy-brink`) that a scene changed. This
//! test reads the real, shipped preset source directly (mirroring
//! `screenplay_preset_std_module.rs`'s `screenplay_preset_path()`) and
//! appends a driving `flow main()` — the one file the native "tree-is-
//! universe" + single-file-claim-dispatch mechanism requires today (see
//! `tests/tier1-native/conventions-screenplay-preset/story.brink`'s own
//! doc for why cross-file `use std::conventions::screenplay` isn't real
//! yet) — through the real native pipeline, binds a recording
//! [`ExternalFnHandler`], and asserts `scene_entered` fires with the
//! claimed `(title, slug)` in call order — proving the wiring is actually
//! reached, not just that the preset still lowers.
//!
//! Because this test drives the real `std/conventions/screenplay.brink`
//! file (not a hand-copied inline constant), reverting the production
//! `scene_entered(title, "");` call in that file's `heading` body (restoring
//! the pre-#2092 shape) makes
//! [`scene_entered_fires_with_the_claimed_title_and_an_empty_slug`] fail
//! with zero recorded calls — verified by hand before landing this file.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

use brink_compiler::OptionOverrides;
use brink_compiler::project;
use brink_format::Value;
use brink_runtime::{ExternalFnHandler, ExternalResult, Step, Story};
use brink_source_tree::InMemory;

/// Path to the shipped preset source, mirroring
/// `screenplay_preset_std_module.rs`'s `screenplay_preset_path()`. The
/// canonical source lives inside `brink-environment`'s own package
/// directory (`crates/internal/brink-environment/std/...`), not at the
/// repo root, so it packages into the published crate's tarball (the
/// crate's `include_str!` mount needs it there — see the #2080 review
/// finding on out-of-package `include_str!` in a published lib).
/// `CARGO_MANIFEST_DIR` for this crate is
/// `crates/internal/brink-test-harness`; one `..` reaches `crates/internal`.
/// Compile a story that is its own conventions module.
fn compile(source: String) -> brink_format::StoryData {
    let config = "[project]\nconventions = \"story.brink\"\n".to_owned();
    let files = BTreeMap::from([
        ("brink.toml".to_owned(), config),
        ("story.brink".to_owned(), source),
    ]);
    let files = InMemory::new(files);
    let project = project::open(&files, "story.brink", &OptionOverrides::default());
    let output = project::compile(&project.expect("opens"));
    output
        .unwrap_or_else(|e| panic!("preset + driver must compile: {e:?}"))
        .data
}

fn screenplay_preset_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("brink-environment")
        .join("std")
        .join("conventions")
        .join("screenplay.brink")
}

/// The real, shipped preset source plus a driving `flow main()` in the one
/// file the native "tree-is-universe" + single-file-claim-dispatch
/// mechanism requires today.
fn screenplay_preset_with_driver() -> String {
    let path = screenplay_preset_path();
    let preset = std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("failed to read {}: {e}", path.display()));
    format!(
        "{preset}\n\
flow main() {{\n\
  INT. MARKET SQUARE - NIGHT\n\
  The square is empty.\n\
  -> END\n\
}}\n"
    )
}

/// The same driver, but the heading now spells an explicit `[slug]` (issue
/// #2077 makes this claimable at all — before that ruling this whole file
/// would fall to a loud `E129` instead of compiling).
fn screenplay_preset_with_slugged_driver() -> String {
    let path = screenplay_preset_path();
    let preset = std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("failed to read {}: {e}", path.display()));
    format!(
        "{preset}\n\
flow main() {{\n\
  INT. MARKET SQUARE - NIGHT [market]\n\
  The square is empty.\n\
  -> END\n\
}}\n"
    )
}

/// Records every external call it sees, resolving `scene_entered` to
/// `Value::Null` (a fire-and-forget host notification) and falling back to
/// the ink-declared body for anything else (there is nothing else to call
/// in this fixture, but this keeps the handler honest about its scope).
struct RecordingHandler {
    calls: RefCell<Vec<(String, Vec<Value>)>>,
}

impl RecordingHandler {
    fn new() -> Self {
        Self {
            calls: RefCell::new(Vec::new()),
        }
    }
}

impl ExternalFnHandler for RecordingHandler {
    fn call(&self, name: &str, args: &[Value]) -> ExternalResult {
        self.calls
            .borrow_mut()
            .push((name.to_string(), args.to_vec()));
        match name {
            "scene_entered" => ExternalResult::Resolved(Value::Null),
            _ => ExternalResult::Fallback,
        }
    }
}

#[test]
fn scene_entered_fires_with_the_claimed_title_and_an_empty_slug() {
    let source = screenplay_preset_with_driver();
    let story_data = compile(source);

    let (program, line_tables) =
        brink_runtime::link(&story_data).expect("compiled screenplay preset must link");
    let mut story = Story::<brink_runtime::DotNetRng>::new(Arc::new(program), line_tables);
    let handler = RecordingHandler::new();

    let mut text = String::new();
    loop {
        match story
            .continue_single_with(&handler)
            .expect("screenplay preset + scene_entered fallback must run without a runtime fault")
        {
            Step::Line(line) => text.push_str(&line.text),
            Step::Done | Step::End => break,
            Step::Choices(_) => panic!("fixture is choice-free"),
            Step::Suspended => panic!("fixture never suspends — no pending external"),
        }
    }

    let calls = handler.calls.into_inner();
    assert_eq!(
        calls,
        vec![(
            "scene_entered".to_string(),
            vec![
                Value::String("MARKET SQUARE - NIGHT".into()),
                Value::String(String::new().into()),
            ],
        )],
        "the heading handler must call scene_entered exactly once, with the \
         claimed title and an empty (pass-through, not derived) slug"
    );
    assert!(
        text.contains("-- INT. MARKET SQUARE - NIGHT --"),
        "the heading handler must still emit its display text alongside \
         the host notification, not instead of it — got {text:?}"
    );
}

/// Issue #2077 pins the same boundary this file's module doc states for
/// #2078: "slug = addressability, claim = presentation/metadata". Claiming
/// now succeeds on a slugged heading, but the captured slug is delivered
/// only to `HirFile::element_matches` (tooling), not wired into this
/// handler's own `scene_entered` call — `heading`'s body still hardcodes
/// `scene_entered(title, "")` verbatim. This test is the same driver as
/// [`scene_entered_fires_with_the_claimed_title_and_an_empty_slug`] with one
/// difference — the heading now spells `[market]` — asserting the recorded
/// call is BYTE-IDENTICAL regardless. If a future change wires the reserved
/// slug capture into this call (issue #2078's territory), this assertion is
/// the one that should change, deliberately, not by accident.
#[test]
fn scene_entered_still_receives_an_empty_slug_even_when_the_heading_spells_one() {
    let source = screenplay_preset_with_slugged_driver();
    let story_data = compile(source);

    let (program, line_tables) =
        brink_runtime::link(&story_data).expect("compiled screenplay preset must link");
    let mut story = Story::<brink_runtime::DotNetRng>::new(Arc::new(program), line_tables);
    let handler = RecordingHandler::new();

    let mut text = String::new();
    loop {
        match story
            .continue_single_with(&handler)
            .expect("slugged screenplay preset must run without a runtime fault")
        {
            Step::Line(line) => text.push_str(&line.text),
            Step::Done | Step::End => break,
            Step::Choices(_) => panic!("fixture is choice-free"),
            Step::Suspended => panic!("fixture never suspends — no pending external"),
        }
    }

    let calls = handler.calls.into_inner();
    assert_eq!(
        calls,
        vec![(
            "scene_entered".to_string(),
            vec![
                Value::String("MARKET SQUARE - NIGHT".into()),
                Value::String(String::new().into()),
            ],
        )],
        "an explicit `[slug]` on the heading must not change what \
         `scene_entered` receives — the slug isn't wired into the call \
         today (issue #2078's territory, deliberately untouched)"
    );
    assert!(
        text.contains("-- INT. MARKET SQUARE - NIGHT --"),
        "the rendered display text must be identical to the unslugged case \
         — the slug is stripped before the pattern ever sees the line: got \
         {text:?}"
    );
}
