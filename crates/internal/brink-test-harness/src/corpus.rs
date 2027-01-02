//! Test-case discovery and golden episode loading for corpus tests.

use std::path::{Path, PathBuf};

use brink_source_tree::Walk;

use crate::episode::Episode;
use crate::explorer::ExploreConfig;

/// Case-data directories [`collect_recursive`] never descends into: they
/// hold a case's fixtures, never nested cases, so walking them is pure
/// waste. Pruned *on top of* the standing `target/`/`.git/`/`node_modules/`
/// policy [`Walk`] applies by construction (issue #1433).
const CASE_DATA_DIRS: [&str; 2] = ["episodes", "oracle"];

/// `tests/tier4-generated/` — the capture tier (issue #3380,
/// `docs/program-generator-spec.md` §5): shrunk generated stories with a
/// golden the inkjs oracle produced (or the C# oracle re-blessed). Its
/// cases carry `oracle/*.oracle.json` exactly like a curated case, so the
/// shared walk below prunes the directory by name: the tier is
/// self-contained with its own must-pass target (`tier4_generated.rs`) and
/// must never leak into `RATCHET_EPISODE_COUNT`, the sanction, or the
/// respell sweep. [`collect_generated_cases`] is the one way in.
pub const GENERATED_TIER_DIR: &str = "tier4-generated";

/// Recursively find directories containing `story.ink`.
pub fn collect_test_cases(root: &Path) -> Vec<PathBuf> {
    let mut result = Vec::new();
    collect_recursive(root, &mut result, |dir| dir.join("story.ink").exists());
    result.sort();
    result
}

/// Recursively find directories containing an `oracle/` subdirectory with `.oracle.json` files.
pub fn collect_oracle_cases(root: &Path) -> Vec<PathBuf> {
    let mut result = Vec::new();
    collect_recursive(root, &mut result, |dir| {
        let oracle_dir = dir.join("oracle");
        oracle_dir.is_dir()
            && std::fs::read_dir(&oracle_dir).is_ok_and(|entries| {
                entries
                    .flatten()
                    .any(|e| e.path().to_string_lossy().contains(".oracle.json"))
            })
    });
    result.sort();
    result
}

/// True for a case whose fixture is *deliberately* a compile-error probe
/// (`metadata.toml` sets `mode = "compile_error"`). Such a case is expected
/// to disagree with "success", not with a golden.
pub fn is_compile_error_case(case_dir: &Path) -> bool {
    let meta_path = case_dir.join("metadata.toml");
    std::fs::read_to_string(meta_path).is_ok_and(|s| {
        s.lines()
            .any(|line| line.trim() == r#"mode = "compile_error""#)
    })
}

/// The GitHub issue number (as written in `metadata.toml`, e.g. `"#3395"`)
/// backing this case's known, permanent divergence from the C# oracle —
/// `[source] expected_mismatch = "#NNNN"`.
///
/// Before issue #3402, a case deliberately added to lock in a documented
/// mismatch (e.g. the two `#3395` lift-order cases) was excluded from
/// `oracle_snapshots.rs`'s `RATCHET_EPISODE_COUNT` only by a prose doc
/// comment enumerating which cases those were — nothing
/// asserted *which* cases were the expected failures, so a case silently
/// swapping places (one fixed, an unrelated one regressing) could leave the
/// totals looking flat. `oracle_snapshots.rs` and `corpus_report.rs` both
/// read this field instead: paired with [`mismatch_flag_verdict`], a flagged
/// case whose episodes all now match the oracle is reported as
/// unexpectedly fixed (remove the flag, raise the ratchet) rather than
/// silently absorbed.
///
/// Returns `None` when `metadata.toml` is missing, unreadable, not valid
/// TOML, has no `[source]` table, or that table has no `expected_mismatch`
/// key.
///
/// A parsed `metadata.toml` carrying `expected_mismatch` anywhere other than
/// `[source]` as a string — a top-level key, a key under a different table
/// (e.g. an append-to-end landing in `[classification]`), or a non-string
/// value like a bare integer — fails loudly via `assert!` rather than
/// silently returning `None`. Reverting to "unflagged" on a misplaced or
/// mistyped flag is exactly the silent drift issue #3402 exists to kill.
pub fn expected_mismatch_issue(case_dir: &Path) -> Option<String> {
    expected_mismatch_issue_in(&case_dir.join("metadata.toml"))
}

/// [`expected_mismatch_issue`] over an explicit metadata file — the capture
/// tier's `case.toml` (issue #3380) carries the same `[source]
/// expected_mismatch` field with the same rules.
pub fn expected_mismatch_issue_in(meta_path: &Path) -> Option<String> {
    let text = std::fs::read_to_string(meta_path).ok()?;
    let doc: toml::Value = toml::from_str(&text).ok()?;
    let table = doc.as_table()?;

    assert!(
        !table.contains_key("expected_mismatch"),
        "{}: `expected_mismatch` must live in `[source]`, not at the top level",
        meta_path.display(),
    );
    for (table_name, value) in table {
        if table_name == "source" {
            continue;
        }
        let misplaced = value
            .as_table()
            .is_some_and(|sub| sub.contains_key("expected_mismatch"));
        assert!(
            !misplaced,
            "{}: `expected_mismatch` must live in `[source]`, not `[{table_name}]`",
            meta_path.display(),
        );
    }

    let source = table.get("source").and_then(toml::Value::as_table)?;
    let value = source.get("expected_mismatch")?;
    let issue = value.as_str();
    assert!(
        issue.is_some(),
        "{}: `[source] expected_mismatch` must be a quoted issue string like \"#3395\", not {value:?}",
        meta_path.display(),
    );
    issue.map(str::to_string)
}

/// The oracle-conformance verdict for one case, once its
/// [`expected_mismatch_issue`] flag (if any) is folded in — the single
/// definition shared by `oracle_snapshots.rs`'s ratchet-arithmetic assertion
/// and `corpus_report.rs`'s expected-mismatch backlog listing, so
/// "unexpectedly fixed" cannot drift into two different meanings between
/// the two (issue #3402).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MismatchFlagVerdict {
    /// No `expected_mismatch` flag on this case — ordinary pass/fail
    /// accounting applies, unchanged from before #3402.
    Unflagged,
    /// Flagged, and still mismatching or missing episodes against the
    /// oracle — the expected, steady state for a case pinning a known,
    /// unfixed divergence.
    ExpectedAndStillMismatching,
    /// Flagged, but every one of its episodes now matches the oracle: the
    /// underlying bug is fixed. The flag must be removed from
    /// `metadata.toml` and `RATCHET_EPISODE_COUNT` raised in the same
    /// change — this case's episodes are not yet counted toward the floor.
    UnexpectedlyFixed,
}

/// Compute a case's [`MismatchFlagVerdict`] from its flag state and episode
/// counts. Pure and side-effect-free so both harness tests can call it
/// directly instead of each re-deriving the same three-way branch by hand.
pub fn mismatch_flag_verdict(
    expected_mismatch: Option<&str>,
    episodes_mismatch: usize,
    episodes_missing: usize,
) -> MismatchFlagVerdict {
    match expected_mismatch {
        None => MismatchFlagVerdict::Unflagged,
        Some(_) if episodes_mismatch == 0 && episodes_missing == 0 => {
            MismatchFlagVerdict::UnexpectedlyFixed
        }
        Some(_) => MismatchFlagVerdict::ExpectedAndStillMismatching,
    }
}

/// True when `case_dir`'s `story.ink` is missing or empty/whitespace-only —
/// a case with nothing to compile, skipped for the same reason as
/// [`is_compile_error_case`] and by the same callers.
pub fn has_empty_source(case_dir: &Path) -> bool {
    let ink_path = case_dir.join("story.ink");
    std::fs::read_to_string(ink_path).is_ok_and(|s| s.trim().is_empty())
}

/// Every immediate subdirectory of `root` (e.g. `tests/tier1-native/`),
/// sorted — walked rather than listed, so a newly-added corpus case is
/// swept automatically by every caller with no `known`-list to drift. Returns an empty `Vec` if `root` cannot be read; callers that
/// expect a nonempty corpus already assert a floor on the result, so an
/// unreadable root fails loudly there instead of panicking here.
pub fn native_case_names(root: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(root).map_or_default(|entries| {
        entries
            .flatten()
            .filter(|e| e.path().is_dir())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect()
    });
    names.sort();
    names
}

/// Push every directory at or below `dir` that satisfies `predicate` onto
/// `out`. The descent is the shared [`Walk`], so it prunes the standing
/// ignored-directory policy as well as [`CASE_DATA_DIRS`]; `dir` itself is
/// never pruned (a [`Walk`] contract), so a corpus root that happens to be
/// named like one of them is still enumerated. Callers sort `out`.
fn collect_recursive(dir: &Path, out: &mut Vec<PathBuf>, predicate: impl Fn(&Path) -> bool + Copy) {
    if predicate(dir) {
        out.push(dir.to_path_buf());
    }

    for entry in Walk::new(dir)
        .prune_also(CASE_DATA_DIRS)
        .prune_also([GENERATED_TIER_DIR])
        .flatten()
    {
        if entry.is_dir() && predicate(entry.path()) {
            out.push(entry.into_path());
        }
    }
}

/// Load golden episode files from a test case's `episodes/` directory.
///
/// Returns episodes sorted by filename (e0, e1, ...).
pub fn load_golden_episodes(case_dir: &Path) -> Result<Vec<Episode>, String> {
    let episodes_dir = case_dir.join("episodes");
    if !episodes_dir.is_dir() {
        return Err(format!("no episodes/ directory in {}", case_dir.display()));
    }

    let mut paths: Vec<PathBuf> = std::fs::read_dir(&episodes_dir)
        .map_err(|e| format!("read episodes dir: {e}"))?
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e == "json")
                && p.to_string_lossy().contains(".episode.")
        })
        .collect();
    paths.sort();

    let mut episodes = Vec::with_capacity(paths.len());
    for path in &paths {
        let content =
            std::fs::read_to_string(path).map_err(|e| format!("read {}: {e}", path.display()))?;
        let ep: Episode =
            serde_json::from_str(&content).map_err(|e| format!("parse {}: {e}", path.display()))?;
        episodes.push(ep);
    }

    Ok(episodes)
}

/// Load a golden transcript file (e.g. `expected.txt`) for a corpus case,
/// rejecting vacuous goldens.
///
/// Returns `Err` — naming the case and the exact problem — if the file is
/// missing, OR present but empty/whitespace-only. A missing file already
/// fails loudly via `read_to_string`'s `Err`, but an *empty* golden is a
/// silent trap: it trivially matches empty actual output, so a case whose
/// compiled program silently produces no output (a real bug) passes the
/// comparison anyway. This must be a hard error, never a silent pass — see
/// issue #1079 (the `#901` MCTS-review blocker: `mcts-lite`'s `expected.txt`
/// briefly shipped as a 0-byte file and the golden-file assertion passed).
pub fn load_golden_transcript(path: &Path, case_label: &str) -> Result<String, String> {
    let content = std::fs::read_to_string(path).map_err(|e| {
        format!(
            "missing golden transcript for {case_label}: {}: {e}",
            path.display()
        )
    })?;
    if content.trim().is_empty() {
        return Err(format!(
            "vacuous golden transcript for {case_label}: {} is empty (or whitespace-only). \
             An empty expected.txt trivially matches empty actual output and can mask a real \
             bug (e.g. a case that silently produces no output) — populate it with the case's \
             real expected output instead of leaving it blank.",
            path.display()
        ));
    }
    Ok(content)
}

/// Compile a native `.brink` file from disk with the brink compiler, link,
/// and run it to completion, returning the concatenated output text.
///
/// Used by the `tests/tier1-native/` self-referential golden corpus
/// (issue #1529 — see `tier1_native.rs`'s module doc for why this corpus
/// has no oracle to diff against) and by `corpus_report`'s native section,
/// so the two never drift on how a case is run. Every case in that corpus
/// is a straight-line, choice-free program by convention (mirroring
/// `tests/tier1-brink/`'s own convention) — a case that presents choices
/// is a fixture-authoring bug, so this surfaces it as an `Err` rather than
/// guessing which choice to take.
///
/// Returns `Err` on any compile error, link error, or runtime fault, if
/// the program ever reaches [`brink_runtime::Step::Choices`], or if it
/// produces more than [`brink_runtime::FlowInstance::LINE_LIMIT`] lines
/// without reaching a terminal one.
///
/// The line count is capped so a fixture that diverts back to itself while
/// emitting text (e.g. `flow main() { Hi -> main }`) fails loudly instead
/// of hanging `cargo test --workspace` or `corpus_report` — see the repo's
/// "VM tests must not hang" / "guard against unbounded growth" rules. This
/// mirrors [`brink_runtime::FlowInstance::drive_to_terminal`]'s own
/// `LINE_LIMIT` cap; `continue_single` alone only enforces the per-line
/// step limit, not a cap on the number of lines produced.
pub fn run_native_transcript(brink_path: &Path) -> Result<String, String> {
    let data = compile_story(brink_path)?;
    drive_native_transcript(&data, &brink_path.display().to_string())
}

/// Compile the story whose main file is at `main`, as `brink compile` does.
pub fn compile_story(main: &Path) -> Result<brink_format::StoryData, String> {
    let output = brink_compiler::compile_path(main)
        .map_err(|e| format!("compile {}: {}", main.display(), why(&e)))?;
    Ok(output.data)
}

/// Why a story didn't compile, with every error.
fn why(error: &brink_compiler::CompileError) -> String {
    match error {
        brink_compiler::CompileError::Diagnostics(diagnostics) => format!("{diagnostics:?}"),
        error => error.to_string(),
    }
}

/// Compile a `.ink` file with the brink compiler, link, and explore.
///
/// Returns `Err` if compilation or linking fails.
pub fn explore_from_ink(ink_path: &Path, config: &ExploreConfig) -> Result<Vec<Episode>, String> {
    compile_and_explore_from_ink(ink_path, config).map(|(_, episodes)| episodes)
}

/// Compile a `.ink` file, link, explore, and also return the [`StoryData`].
///
/// Useful when the caller needs to inspect or dump the compiled data on failure.
pub fn compile_and_explore_from_ink(
    ink_path: &Path,
    config: &ExploreConfig,
) -> Result<(brink_format::StoryData, Vec<Episode>), String> {
    let data = compile_story(ink_path)?;
    let episodes = link_and_explore(&data, config)?;
    Ok((data, episodes))
}

fn link_and_explore(
    data: &brink_format::StoryData,
    config: &ExploreConfig,
) -> Result<Vec<Episode>, String> {
    let (program, line_tables) = brink_runtime::link(data).map_err(|e| format!("link: {e}"))?;
    Ok(crate::explore(
        std::sync::Arc::new(program),
        line_tables,
        config,
    ))
}

/// Compile an entry from disk (`.ink` or `.brink`) and return both the
/// compiled story and its `.inkb` bytes — the pair the equivalence oracle
/// (`crate::trace`) takes: bytes for [`crate::trace::trace_diff`], the
/// [`brink_format::StoryData`] for
/// [`crate::trace::line_identity_diff`].
pub fn compile_entry_to_inkb(entry: &Path) -> Result<(brink_format::StoryData, Vec<u8>), String> {
    let data = compile_story(entry)?;
    let bytes = crate::trace::to_inkb(&data);
    Ok((data, bytes))
}

/// Write `source` to a scratch file named `file_name` and compile it with
/// [`compile_entry_to_inkb`].
///
/// The scratch directory is unique per process and per call, and is removed
/// before returning whether or not the compile succeeded.
pub fn compile_source_to_inkb(
    label: &str,
    file_name: &str,
    source: &str,
) -> Result<(brink_format::StoryData, Vec<u8>), String> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);

    let nonce = COUNTER.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "brink-trace-{label}-{}-{nonce}",
        std::process::id()
    ));
    std::fs::remove_dir_all(&dir).ok();
    std::fs::create_dir_all(&dir).map_err(|e| format!("create scratch dir: {e}"))?;
    let path = dir.join(file_name);
    let written = std::fs::write(&path, source).map_err(|e| format!("write scratch source: {e}"));
    let result = written.and_then(|()| compile_entry_to_inkb(&path));
    std::fs::remove_dir_all(&dir).ok();
    result
}

/// Drive a compiled [`brink_format::StoryData`] to completion, returning the
/// concatenated output text, with the limits that [`run_native_transcript`]
/// describes.
fn drive_native_transcript(
    data: &brink_format::StoryData,
    case_label: &str,
) -> Result<String, String> {
    let (program, line_tables) =
        brink_runtime::link(data).map_err(|e| format!("link {case_label}: {e}"))?;
    let mut story = brink_runtime::Story::<brink_runtime::DotNetRng>::new(
        std::sync::Arc::new(program),
        line_tables,
    );

    let mut out = String::new();
    let mut line_count = 0usize;
    loop {
        match story
            .continue_single()
            .map_err(|e| format!("runtime error in {case_label}: {e}"))?
        {
            brink_runtime::Step::Line(line) => out.push_str(&line.text),
            brink_runtime::Step::Done
            | brink_runtime::Step::End
            | brink_runtime::Step::Suspended => {
                break;
            }
            brink_runtime::Step::Choices(_) => {
                return Err(format!(
                    "{case_label} presented choices — tier1-native cases must be choice-free \
                     straight-line programs"
                ));
            }
        }
        line_count += 1;
        if line_count >= brink_runtime::FlowInstance::LINE_LIMIT {
            return Err(format!(
                "{case_label} produced {line_count} lines without reaching a terminal step — \
                 exceeded FlowInstance::LINE_LIMIT ({})",
                brink_runtime::FlowInstance::LINE_LIMIT
            ));
        }
    }
    Ok(out)
}

/// Compile a `.brink` native source string, link, explore, and also return
/// the [`brink_format::StoryData`] — the native analogue of
/// [`compile_and_explore_from_ink`].
///
/// The source is a project by itself, without a `brink.toml`. A `Warning` is an
/// `Err` too: a fixture that has one isn't the program its author meant.
pub fn compile_and_explore_from_brink_native(
    src: &str,
    config: &ExploreConfig,
) -> Result<(brink_format::StoryData, Vec<Episode>), String> {
    let output = brink_compiler::compile("story.brink", |_| Ok(src.to_owned()))
        .map_err(|e| format!("compile: {}", why(&e)))?;
    let mut warnings = output.warnings.iter();
    if let Some(warning) = warnings.find(|w| w.severity == brink_ir::Severity::Warning) {
        return Err(format!("warning: {warning:?}"));
    }
    let episodes = link_and_explore(&output.data, config)?;
    Ok((output.data, episodes))
}

/// [`compile_and_explore_from_brink_native`], discarding the compiled
/// [`brink_format::StoryData`] — the native analogue of
/// [`explore_from_ink`] for callers that only need episodes.
pub fn explore_from_brink_native(
    src: &str,
    config: &ExploreConfig,
) -> Result<Vec<Episode>, String> {
    compile_and_explore_from_brink_native(src, config).map(|(_, episodes)| episodes)
}

#[cfg(test)]
mod golden_transcript_tests {
    use super::load_golden_transcript;
    use std::path::PathBuf;

    /// A unique scratch file path under the system temp dir, removed on
    /// drop — this module's tests write small fixture files directly
    /// rather than depending on a corpus fixture directory or a new
    /// `tempfile` dependency (not already a workspace dep).
    struct ScratchFile(PathBuf);

    impl ScratchFile {
        fn new(name: &str) -> Self {
            let path = std::env::temp_dir().join(format!(
                "brink-test-harness-golden-{name}-{}.txt",
                std::process::id(),
            ));
            Self(path)
        }

        fn write(&self, content: &str) {
            std::fs::write(&self.0, content).expect("write scratch golden file");
        }

        fn path(&self) -> &std::path::Path {
            &self.0
        }
    }

    impl Drop for ScratchFile {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }

    #[test]
    fn missing_golden_file_is_a_clear_error_not_a_panic() {
        let path = std::env::temp_dir().join("brink-test-harness-golden-does-not-exist.txt");
        let err = load_golden_transcript(&path, "some-case")
            .expect_err("missing golden file must be an Err, never a silent pass");
        assert!(
            err.contains("missing golden transcript"),
            "error should clearly name the problem, got: {err}"
        );
        assert!(
            err.contains("some-case"),
            "error should name the case, got: {err}"
        );
    }

    #[test]
    fn empty_golden_file_is_rejected_as_vacuous() {
        let scratch = ScratchFile::new("empty");
        scratch.write("");
        let err = load_golden_transcript(scratch.path(), "empty-case")
            .expect_err("a 0-byte golden must be rejected, never silently treated as a pass");
        assert!(
            err.contains("vacuous golden transcript"),
            "error should clearly name the problem, got: {err}"
        );
        assert!(
            err.contains("empty-case"),
            "error should name the case, got: {err}"
        );
    }

    #[test]
    fn whitespace_only_golden_file_is_rejected_as_vacuous() {
        let scratch = ScratchFile::new("whitespace");
        scratch.write("   \n\n\t \n");
        let err = load_golden_transcript(scratch.path(), "whitespace-case")
            .expect_err("a whitespace-only golden must be rejected as vacuous too");
        assert!(
            err.contains("vacuous golden transcript"),
            "error should clearly name the problem, got: {err}"
        );
    }

    #[test]
    fn non_empty_golden_file_loads_its_exact_content() {
        let scratch = ScratchFile::new("real");
        scratch.write("Total cost: 12\n");
        let content = load_golden_transcript(scratch.path(), "real-case")
            .expect("a genuinely non-empty golden must load successfully");
        assert_eq!(content, "Total cost: 12\n");
    }
}

#[cfg(test)]
mod expected_mismatch_tests {
    //! Pins issue #3402: a case's `[source] expected_mismatch` flag must be
    //! read from real `metadata.toml` files (not reimplemented ad hoc by a
    //! caller), and the pass/flag verdict must treat "flagged but still
    //! mismatching" and "flagged and now fixed" as genuinely different
    //! outcomes.
    use super::{MismatchFlagVerdict, expected_mismatch_issue, mismatch_flag_verdict};
    use std::path::PathBuf;

    /// A unique scratch directory under the system temp dir, holding a
    /// hand-written `metadata.toml` — removed on drop. Mirrors this module's
    /// existing `ScratchFile` pattern (see `golden_transcript_tests` above)
    /// rather than depending on a real corpus fixture for the synthetic
    /// cases below.
    struct ScratchCaseDir(PathBuf);

    impl ScratchCaseDir {
        fn new(name: &str) -> Self {
            let path = std::env::temp_dir().join(format!(
                "brink-test-harness-expected-mismatch-{name}-{}",
                std::process::id(),
            ));
            std::fs::create_dir_all(&path).expect("create scratch case dir");
            Self(path)
        }

        fn write_metadata(&self, content: &str) {
            std::fs::write(self.0.join("metadata.toml"), content)
                .expect("write scratch metadata.toml");
        }

        fn path(&self) -> &std::path::Path {
            &self.0
        }
    }

    impl Drop for ScratchCaseDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn reads_the_field_from_the_source_table() {
        let scratch = ScratchCaseDir::new("flagged");
        scratch.write_metadata(
            "description = \"a flagged case\"\n\
             mode = \"runtime\"\n\
             \n\
             [source]\n\
             origin = \"brink\"\n\
             original_id = \"flagged\"\n\
             expected_mismatch = \"#3395\"\n",
        );
        assert_eq!(
            expected_mismatch_issue(scratch.path()),
            Some("#3395".to_string())
        );
    }

    #[test]
    fn returns_none_when_the_field_is_absent() {
        let scratch = ScratchCaseDir::new("unflagged");
        scratch.write_metadata(
            "description = \"an ordinary case\"\n\
             mode = \"runtime\"\n\
             \n\
             [source]\n\
             origin = \"brink\"\n\
             original_id = \"unflagged\"\n",
        );
        assert_eq!(expected_mismatch_issue(scratch.path()), None);
    }

    #[test]
    fn returns_none_when_metadata_toml_is_missing() {
        let scratch = ScratchCaseDir::new("no-metadata");
        assert_eq!(expected_mismatch_issue(scratch.path()), None);
    }

    #[test]
    fn returns_none_when_metadata_toml_is_malformed() {
        let scratch = ScratchCaseDir::new("malformed");
        scratch.write_metadata("this is not [ valid toml");
        assert_eq!(expected_mismatch_issue(scratch.path()), None);
    }

    #[test]
    #[should_panic(expected = "top level")]
    fn panics_when_the_flag_is_at_top_level() {
        let scratch = ScratchCaseDir::new("top-level-flag");
        scratch.write_metadata(
            "description = \"a case with a misplaced flag\"\n\
             mode = \"runtime\"\n\
             expected_mismatch = \"#1234\"\n\
             \n\
             [source]\n\
             origin = \"brink\"\n\
             original_id = \"top-level-flag\"\n",
        );
        let _ = expected_mismatch_issue(scratch.path());
    }

    #[test]
    #[should_panic(expected = "[classification]")]
    fn panics_when_the_flag_is_appended_into_the_wrong_table() {
        // Mirrors the real failure mode: appending a line to the end of a
        // metadata.toml whose `[source]` table is followed by
        // `[classification]` lands the new key in the wrong table.
        let scratch = ScratchCaseDir::new("wrong-table-flag");
        scratch.write_metadata(
            "description = \"a case with the flag appended to the end\"\n\
             mode = \"runtime\"\n\
             \n\
             [source]\n\
             origin = \"brink\"\n\
             original_id = \"wrong-table-flag\"\n\
             \n\
             [classification]\n\
             tier = 2\n\
             expected_mismatch = \"#1234\"\n",
        );
        let _ = expected_mismatch_issue(scratch.path());
    }

    #[test]
    #[should_panic(expected = "quoted issue string")]
    fn panics_when_the_flag_value_is_not_a_string() {
        let scratch = ScratchCaseDir::new("non-string-flag");
        scratch.write_metadata(
            "description = \"a case with a bare-integer flag\"\n\
             mode = \"runtime\"\n\
             \n\
             [source]\n\
             origin = \"brink\"\n\
             original_id = \"non-string-flag\"\n\
             expected_mismatch = 1234\n",
        );
        let _ = expected_mismatch_issue(scratch.path());
    }

    /// The real migration target (issue #3402) was the two `#3395`
    /// lift-order fixtures, flagged from the day they were added. The #3395
    /// fix (2026-09-04) flipped both and removed their flags in the same
    /// change — the life cycle the flag exists for — so all three lift-order
    /// cases now read as unflagged, and the fixtures still parse (a flag
    /// misplaced or mistyped would panic above, not read as `None`).
    #[test]
    fn the_real_3395_fixtures_are_unflagged_after_the_fix() {
        let tests_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("..")
            .join("tests")
            .join("tier2")
            .join("evaluation");

        for case in [
            "lift-order-seq-fn-cond",
            "lift-order-fn-then-cond",
            "lift-order-cond-then-fn",
        ] {
            let dir = tests_root.join(case);
            assert!(
                dir.join("metadata.toml").is_file(),
                "{case}: the fixture must still exist"
            );
            assert_eq!(
                expected_mismatch_issue(&dir),
                None,
                "{case} must NOT carry expected_mismatch — #3395 is fixed and the ratchet counts it"
            );
        }
    }

    #[test]
    fn verdict_is_unflagged_when_there_is_no_flag() {
        assert_eq!(
            mismatch_flag_verdict(None, 0, 0),
            MismatchFlagVerdict::Unflagged
        );
        assert_eq!(
            mismatch_flag_verdict(None, 3, 1),
            MismatchFlagVerdict::Unflagged
        );
    }

    #[test]
    fn verdict_is_expected_when_flagged_and_still_mismatching() {
        assert_eq!(
            mismatch_flag_verdict(Some("#1234"), 1, 0),
            MismatchFlagVerdict::ExpectedAndStillMismatching
        );
        assert_eq!(
            mismatch_flag_verdict(Some("#1234"), 0, 1),
            MismatchFlagVerdict::ExpectedAndStillMismatching
        );
    }

    #[test]
    fn verdict_is_unexpectedly_fixed_when_flagged_but_clean() {
        assert_eq!(
            mismatch_flag_verdict(Some("#1234"), 0, 0),
            MismatchFlagVerdict::UnexpectedlyFixed
        );
    }
}

// ---------------------------------------------------------------------------
// The capture tier (issue #3380)
// ---------------------------------------------------------------------------

/// Where a `tests/tier4-generated/` case came from and who blessed its
/// golden — the `[provenance]` table of its `case.toml`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GeneratedProvenance {
    /// `"proptest"` (a shrunk counterexample) or `"probe"` (a hand-minimised
    /// story from reference-differential probing).
    pub source: String,
    /// The property that failed (`"inkjs_differential"`, …) or the probe.
    pub property: String,
    /// The proptest seed, when one was recorded.
    pub seed: Option<String>,
    /// `"inkjs"` — the golden came from `tools/inkjs-oracle` — or `"csharp"`
    /// once a maintainer re-blessed it with the C# oracle.
    pub oracle_source: String,
    /// The issue the case reproduces, when it reproduces one.
    pub issue: Option<String>,
}

/// One case of the capture tier: its directory, name and provenance. The
/// expected-mismatch flag is read separately through
/// [`expected_mismatch_issue_in`] on `case.toml`, the same road the curated
/// corpus takes for `metadata.toml`.
#[derive(Debug, Clone)]
pub struct GeneratedCase {
    pub dir: PathBuf,
    pub name: String,
    pub provenance: GeneratedProvenance,
}

/// The case directories directly under `<tests>/tier4-generated/`, sorted —
/// every directory there that carries a `case.toml`.
pub fn collect_generated_cases(tests_root: &Path) -> Vec<PathBuf> {
    let root = tests_root.join(GENERATED_TIER_DIR);
    let mut dirs: Vec<PathBuf> = std::fs::read_dir(&root)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.is_dir() && p.join("case.toml").is_file())
        .collect();
    dirs.sort();
    dirs
}

/// Parse a capture-tier case's `case.toml`.
///
/// # Errors
/// A missing or malformed file, or a `[provenance]` table missing a required
/// key, is an error naming the case — never a silently defaulted case.
pub fn load_generated_case(dir: &Path) -> Result<GeneratedCase, String> {
    let name = dir
        .file_name()
        .map_or_default(|n| n.to_string_lossy().into_owned());
    let meta_path = dir.join("case.toml");
    let text = std::fs::read_to_string(&meta_path)
        .map_err(|e| format!("{name}: read {}: {e}", meta_path.display()))?;
    let doc: toml::Value =
        toml::from_str(&text).map_err(|e| format!("{name}: parse {}: {e}", meta_path.display()))?;
    let prov = doc
        .get("provenance")
        .and_then(toml::Value::as_table)
        .ok_or_else(|| format!("{name}: case.toml has no [provenance] table"))?;
    let required = |key: &str| -> Result<String, String> {
        prov.get(key)
            .and_then(toml::Value::as_str)
            .map(str::to_owned)
            .ok_or_else(|| format!("{name}: [provenance] {key} is missing or not a string"))
    };
    let optional = |key: &str| {
        prov.get(key)
            .and_then(toml::Value::as_str)
            .map(str::to_owned)
    };
    let oracle_source = required("oracle-source")?;
    if oracle_source != "inkjs" && oracle_source != "csharp" {
        return Err(format!(
            "{name}: [provenance] oracle-source must be \"inkjs\" or \"csharp\", not {oracle_source:?}"
        ));
    }
    let provenance = GeneratedProvenance {
        source: required("source")?,
        property: required("property")?,
        seed: optional("seed"),
        oracle_source,
        issue: optional("issue"),
    };
    Ok(GeneratedCase {
        dir: dir.to_path_buf(),
        name,
        provenance,
    })
}
