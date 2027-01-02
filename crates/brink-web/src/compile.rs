use std::collections::{BTreeMap, HashMap};

use serde::Serialize;
use wasm_bindgen::prelude::*;

use brink_compiler::project;
use brink_environment::OptionOverrides;
use brink_source_tree::InMemory;

use crate::editor::utf16_index::Utf16Index;
use crate::editor_dto::diagnostic_to_js;

// ── Compilation ─────────────────────────────────────────────────────

/// Build a [`CompileResult`] JSON string from an already-produced compile
/// result, resolving each diagnostic's byte offsets against `source_of` (the
/// text the diagnostic's `path` was actually parsed from — a single-file
/// compile always resolves the same source; a multi-file one, e.g.
/// [`compile_fragment`], looks the path up) and its rendered
/// severity against `options` — the [`brink_db::AnalysisOptions`]
/// [`compile_over_tree`] actually resolved the compile under, so a
/// `[lints]`-re-leveled code renders at the same
/// effective severity it was gated on, not the code's raw default (issue
/// #1367).
fn compile_result_json<'a>(
    options: &brink_db::AnalysisOptions,
    result: Result<brink_compiler::CompileOutput, brink_compiler::CompileError>,
    source_of: impl Fn(&str) -> &'a str,
) -> String {
    match result {
        Ok(output) => {
            let warnings = diagnostics_to_js(&output.warnings, options, source_of);

            let mut bytes = Vec::new();
            brink_format::write_inkb(&output.data, &mut bytes);

            let resp = CompileResult {
                ok: true,
                story_bytes: Some(bytes),
                warnings,
                error: None,
            };
            serde_json::to_string(&resp).unwrap_or_default()
        }
        Err(e) => {
            let (warnings, error) = failure_to_js(e, options, source_of);
            let resp = CompileResult {
                ok: false,
                story_bytes: None,
                warnings,
                error,
            };
            serde_json::to_string(&resp).unwrap_or_default()
        }
    }
}

/// Why there is no story, as the `warnings` and `error` of a result.
fn failure_to_js<'a>(
    error: brink_compiler::CompileError,
    options: &brink_db::AnalysisOptions,
    source_of: impl Fn(&str) -> &'a str,
) -> (Vec<DiagnosticJs>, Option<String>) {
    match error {
        brink_compiler::CompileError::Diagnostics(diags) => {
            (diagnostics_to_js(&diags, options, source_of), None)
        }
        other => (Vec::new(), Some(format!("{other}"))),
    }
}

/// Convert `diags` to their JS shape, resolving offsets through one
/// [`Utf16Index`] per referenced file. A scan from the start of the file for
/// each offset made this O(diagnostics × file size) (#3871, as in #3065).
fn diagnostics_to_js<'a>(
    diags: &[brink_compiler::ResolvedDiagnostic],
    options: &brink_db::AnalysisOptions,
    source_of: impl Fn(&str) -> &'a str,
) -> Vec<DiagnosticJs> {
    let mut indexes: BTreeMap<&str, Utf16Index<'a>> = BTreeMap::new();
    diags
        .iter()
        // `filter_map`: a `[lints] allow` code produces no diagnostic at all
        // (#3173).
        .filter_map(|d| {
            let index = indexes
                .entry(&d.path)
                .or_insert_with(|| Utf16Index::new(source_of(&d.path)));
            diagnostic_to_js(d, index, &options.lints)
        })
        .collect()
}

/// Compile the project in `tree`, whose main file is `entry`, with the settings
/// of its `brink.toml` if it has one.
///
/// The settings come back too: the diagnostics are shown with the severity they
/// have in this project (#1367).
fn compile_over_tree<T>(
    tree: &InMemory,
    entry: &str,
    compile: fn(&brink_db::LiveProject) -> Result<T, brink_compiler::CompileError>,
) -> (
    brink_db::AnalysisOptions,
    Result<T, brink_compiler::CompileError>,
) {
    match project::open(tree, entry, &OptionOverrides::default()) {
        Ok(project) => {
            let options = project.settings().options.clone();
            (options, compile(&project))
        }
        Err(error) => (brink_db::AnalysisOptions::default(), Err(error.into())),
    }
}

/// Compile ink source and return JSON with diagnostics or story data.
#[wasm_bindgen]
pub fn compile(source: &str) -> String {
    let tree = InMemory::new(BTreeMap::from([(
        "main.ink".to_string(),
        source.to_owned(),
    )]));
    let (options, result) = compile_over_tree(&tree, "main.ink", project::compile);
    compile_result_json(&options, result, |_path| source)
}

/// Compile a project to ink JSON, the format that ink's own compiler writes.
/// Experimental: see `brink_compiler::project::compile_ink_json`.
///
/// `sources_json` is `{ "path": "content", ... }` for every file of the
/// project, with its `brink.toml` if it has one, and `entry` is the path of the
/// main file. Returns an [`InkJsonResult`] as JSON.
#[wasm_bindgen]
pub fn compile_ink_json(entry: &str, sources_json: &str) -> String {
    let sources: BTreeMap<String, String> = match serde_json::from_str(sources_json) {
        Ok(sources) => sources,
        Err(e) => {
            let resp = InkJsonResult {
                ok: false,
                ink_json: None,
                warnings: Vec::new(),
                error: Some(format!("sources decode error: {e}")),
            };
            return serde_json::to_string(&resp).unwrap_or_default();
        }
    };
    let tree = InMemory::new(sources.clone());
    let (options, result) = compile_over_tree(&tree, entry, project::compile_ink_json);
    let source_of = |path: &str| sources.get(path).map_or("", String::as_str);
    let resp = match result {
        Ok(output) => InkJsonResult {
            ok: true,
            ink_json: Some(output.json),
            warnings: diagnostics_to_js(&output.warnings, &options, source_of),
            error: None,
        },
        Err(e) => {
            let (warnings, error) = failure_to_js(e, &options, source_of);
            InkJsonResult {
                ok: false,
                ink_json: None,
                warnings,
                error,
            }
        }
    };
    serde_json::to_string(&resp).unwrap_or_default()
}

/// The source-identity checksum of compiled `.inkb` bytes, formatted as
/// `0x{:08x}` — identical to `ProgramModel.checksum`. Lets the studio compare a
/// running program's identity against its latest compile *without* constructing
/// a `StoryRunner` (live-inspector degraded mode, #181 / spec §5): a mismatch
/// means the running program is not the studio's current source.
#[wasm_bindgen]
pub fn program_checksum(story_bytes: &[u8]) -> Result<String, JsError> {
    let data = brink_format::read_inkb(story_bytes)
        .map_err(|e| JsError::new(&format!("decode error: {e}")))?;
    Ok(format!("0x{:08x}", data.source_checksum))
}

/// Structured `ProgramModel` JSON for compiled `.inkb` bytes — identical to
/// `StoryRunner::program_model`, but computed WITHOUT constructing a runner
/// (W7/#3300: since the ruled "no auto-start", compile products must not
/// depend on a running session — the Program Explorer and Compiled Output
/// are compile-bound surfaces).
#[wasm_bindgen]
pub fn program_model_of(story_bytes: &[u8]) -> Result<String, JsError> {
    let data = brink_format::read_inkb(story_bytes)
        .map_err(|e| JsError::new(&format!("decode error: {e}")))?;
    let model = crate::program_model::build(&data);
    serde_json::to_string(&model).map_err(|e| JsError::new(&format!("json error: {e}")))
}

/// The compiled program's lines table, off raw `.inkb` bytes — the static
/// mirror of [`program_model_of`], returning the same `brink_intl::LinesJson`
/// as `StoryRunner::lines_table`.
///
/// Exists because the runner-borne accessor requires a story session, and
/// the Program Explorer's Line tables view (#3339) shows compiled output —
/// which exists the moment a compile lands, with or without a running
/// story.
#[wasm_bindgen]
pub fn lines_table_of(story_bytes: &[u8]) -> Result<String, JsError> {
    let data = brink_format::read_inkb(story_bytes)
        .map_err(|e| JsError::new(&format!("decode error: {e}")))?;
    let lines = brink_intl::export_lines(&data, data.source_checksum);
    serde_json::to_string(&lines).map_err(|e| JsError::new(&format!("json error: {e}")))
}

/// The `.inkt` disassembly text for compiled `.inkb` bytes — identical to
/// `StoryRunner::program_inkt`, runner-free for the same W7/#3300 reason.
#[wasm_bindgen]
pub fn program_inkt_of(story_bytes: &[u8]) -> Result<String, JsError> {
    let data = brink_format::read_inkb(story_bytes)
        .map_err(|e| JsError::new(&format!("decode error: {e}")))?;
    let mut out = String::new();
    brink_format::write_inkt(&data, &mut out)
        .map_err(|e| JsError::new(&format!("inkt error: {e}")))?;
    Ok(out)
}

/// Compile a project's sources plus one synthetic knot/function appended to
/// the entry file — Tier-1 speculative-eval fragment compilation (F5.1,
/// `docs/speculative-eval-spec.md`'s "mechanism B"): the web layer wraps an
/// arbitrary author-typed fragment as a synthetic symbol, then recompiles the
/// whole project with it via this entrypoint so the fragment resolves
/// against the live project's real symbols (globals, knots, lists, …), not
/// just the single string `compile()` serves.
///
/// `sources_json` is `{ "path": "content", ... }` for every file the running
/// program was last compiled from (an `INCLUDE`d path resolves against these
/// keys exactly as `compile_project` resolves against a live `EditorSession`
/// — the only difference is the file set is caller-supplied JSON instead of a
/// stateful session, since a `StoryRunner` keeps no reference to the project
/// that produced it). `entry` must be one of `sources_json`'s keys.
/// `synthetic_source` — already wrapped by the caller as ink
/// `=== function NAME() ===\n~ return (...)\n` / `=== NAME ===\n...\n`, or as
/// native `fn NAME() { return (...); }` / `flow NAME() { ... }`, matching
/// `entry`'s dialect — is appended to the entry file's served content before
/// compiling; nothing else about `entry`'s real content changes, and every
/// other file is served verbatim.
///
/// Returns the same JSON `CompileResult` shape as `compile()`/
/// `compile_project()`: `story_bytes` on success, `warnings`/`error` on
/// failure. A fragment that fails to compile (an unresolved name, a syntax
/// error) surfaces here as ordinary diagnostics, never a panic — the caller
/// tries the expression wrap first and falls back to the content wrap (or
/// vice versa) by calling this twice with different `synthetic_source`s.
///
/// Unlike `compile_project`, this always passes default `OptionOverrides` —
/// no registered host manifest — so a fragment compile never gets a
/// manifest-driven external type/arity/domain diagnostic. The dialect/types/
/// `[lints]` values themselves are still resolved from a `brink.toml`
/// discovered on `sources_json`, exactly as `compile_project` would resolve
/// them, so a served `[lints] deny-warnings = true` (or a deny-leveled code)
/// makes a fragment compile *stricter*, not more lenient — the only
/// leniency guarantee is the absent host manifest. This is benign: the
/// manifest is tooling/author-time-only and never affects codegen or binding
/// liveness, so the recompiled program runs identically; the fragment simply
/// skips an author-time check that has no bearing on a side-effect-proof
/// speculative run.
#[wasm_bindgen]
pub fn compile_fragment(entry: &str, sources_json: &str, synthetic_source: &str) -> String {
    let sources: HashMap<String, String> = match serde_json::from_str(sources_json) {
        Ok(s) => s,
        Err(e) => {
            let resp = CompileResult {
                ok: false,
                story_bytes: None,
                warnings: Vec::new(),
                error: Some(format!("sources decode error: {e}")),
            };
            return serde_json::to_string(&resp).unwrap_or_default();
        }
    };

    // The text actually served for `path`: the entry file gets the synthetic
    // symbol appended, every other (`INCLUDE`d) file is served verbatim. A
    // `BTreeMap` (not the deserialized `HashMap`) both backs the `InMemory`
    // tree `project::open` walks and resolves each diagnostic's byte offsets
    // below, so a diagnostic inside the appended fragment resolves against
    // the exact text it was parsed from.
    let served: BTreeMap<String, String> = sources
        .iter()
        .map(|(path, src)| {
            let content = if path == entry {
                format!("{src}\n\n{synthetic_source}\n")
            } else {
                src.clone()
            };
            (path.clone(), content)
        })
        .collect();

    let tree = InMemory::new(served.clone());
    let (options, result) = compile_over_tree(&tree, entry, project::compile);
    compile_result_json(&options, result, |path| {
        served.get(path).map_or("", String::as_str)
    })
}

#[derive(Serialize)]
pub(crate) struct CompileResult {
    pub(crate) ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) story_bytes: Option<Vec<u8>>,
    pub(crate) warnings: Vec<DiagnosticJs>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) error: Option<String>,
}

/// [`CompileResult`] with ink JSON instead of brink's own format.
#[derive(Serialize)]
pub(crate) struct InkJsonResult {
    pub(crate) ok: bool,
    /// The text of the JSON file.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) ink_json: Option<String>,
    pub(crate) warnings: Vec<DiagnosticJs>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) error: Option<String>,
}

#[derive(Serialize)]
pub(crate) struct DiagnosticJs {
    pub(crate) message: String,
    pub(crate) start: u32,
    pub(crate) end: u32,
    pub(crate) severity: String,
    /// Structured diagnostic code (e.g. `"E065"`), so consumers can filter or
    /// group diagnostics programmatically rather than string-matching the
    /// human-readable `message` (issue #1004: the compile/warnings channel
    /// previously carried `severity` but not the code itself).
    pub(crate) code: String,
    /// Path of the file this diagnostic belongs to. In a multi-file project a
    /// diagnostic may live in an included file rather than the entry, so the
    /// editor uses this to place it on the right tab.
    pub(crate) file: String,
}

// ── Tier-1 fragment compilation (F5.1) ───────────────────────────────
//
// `compile_fragment` is the "mechanism B" primitive: recompile the whole
// project plus a synthetic knot/function appended to the entry file. These
// tests exercise it directly (no wasm32 needed — it's plain Rust behind
// `#[wasm_bindgen]`), covering multi-file `INCLUDE` resolution, both wrap
// shapes, and the no-panic-on-garbage-input guarantee.
#[cfg(test)]
mod compile_fragment_tests {
    use super::compile_fragment;
    use std::collections::HashMap;

    fn sources_json(pairs: &[(&str, &str)]) -> String {
        let map: HashMap<&str, &str> = pairs.iter().copied().collect();
        serde_json::to_string(&map).expect("serialize sources")
    }

    #[test]
    fn expression_wrap_resolves_against_project_globals() {
        let src = sources_json(&[(
            "main.ink",
            "VAR gold = 5\n-> start\n\n=== start ===\nHi.\n-> END\n",
        )]);
        let synthetic = "=== function __eval_test() ===\n~ return (gold + 1)\n";
        let json = compile_fragment("main.ink", &src, synthetic);
        let v: serde_json::Value = serde_json::from_str(&json).expect("valid json");
        assert_eq!(v["ok"], true, "{json}");
        assert!(v["story_bytes"].is_array(), "{json}");
    }

    #[test]
    fn content_wrap_resolves_a_divert_into_an_included_file() {
        let src = sources_json(&[
            (
                "main.ink",
                "INCLUDE other.ink\n-> start\n\n=== start ===\nHi.\n-> END\n",
            ),
            ("other.ink", "=== helper ===\nHelper text.\n-> END\n"),
        ]);
        let synthetic = "=== __eval_test ===\n-> helper\n";
        let json = compile_fragment("main.ink", &src, synthetic);
        let v: serde_json::Value = serde_json::from_str(&json).expect("valid json");
        assert_eq!(v["ok"], true, "{json}");
    }

    #[test]
    fn content_wrap_interpolates_a_live_global() {
        let src = sources_json(&[(
            "main.ink",
            "VAR gold = 5\n-> start\n\n=== start ===\nHi.\n-> END\n",
        )]);
        let synthetic = "=== __eval_test ===\nYou have {gold} gold.\n";
        let json = compile_fragment("main.ink", &src, synthetic);
        let v: serde_json::Value = serde_json::from_str(&json).expect("valid json");
        assert_eq!(v["ok"], true, "{json}");
    }

    #[test]
    fn unresolved_name_is_a_diagnostic_not_a_panic() {
        let src = sources_json(&[("main.ink", "-> start\n\n=== start ===\nHi.\n-> END\n")]);
        let synthetic = "=== __eval_test ===\nYou have {nonexistent} gold.\n";
        let json = compile_fragment("main.ink", &src, synthetic);
        let v: serde_json::Value = serde_json::from_str(&json).expect("valid json");
        assert_eq!(v["ok"], false, "{json}");
        assert!(
            v["warnings"].as_array().is_some_and(|w| !w.is_empty()),
            "unresolved name surfaces as a diagnostic: {json}"
        );
    }

    /// Each diagnostic's UTF-16 range must land on the right text in its OWN
    /// file, past characters whose byte and UTF-16 lengths differ, without
    /// the per-offset scan from the start of the file (#3871).
    #[test]
    fn offsets_are_utf16_in_each_file_without_rescanning_the_source() {
        let main = "INCLUDE other.ink\n-> start\n\n=== start ===\n😀 é {nope_main} \n-> END\n";
        let other = "=== helper ===\ncafé 🎭🎬 {nope_other}\n-> END\n";
        let src = sources_json(&[("main.ink", main), ("other.ink", other)]);

        crate::perf::reset();
        crate::perf::set_enabled(true);
        let json = compile_fragment("main.ink", &src, "=== __eval_test ===\nHi.\n-> END\n");
        let counters = crate::perf::report_json();
        crate::perf::set_enabled(false);
        assert!(!counters.contains("ide.byteToUtf16"), "{counters}");

        let v: serde_json::Value = serde_json::from_str(&json).expect("valid json");
        let diags = v["warnings"].as_array().expect("diagnostics array");
        for (file, source, name) in [
            ("main.ink", main, "nope_main"),
            ("other.ink", other, "nope_other"),
        ] {
            let units: Vec<u16> = source.encode_utf16().collect();
            let found = diags.iter().filter(|d| d["file"] == file).any(|d| {
                let at = |key: &str| {
                    usize::try_from(d[key].as_u64().expect("an offset")).expect("fits in usize")
                };
                units
                    .get(at("start")..at("end"))
                    .is_some_and(|range| String::from_utf16_lossy(range) == name)
            });
            assert!(found, "no diagnostic on `{name}` in {file}: {json}");
        }
    }

    #[test]
    fn missing_entry_file_reports_an_error_not_a_panic() {
        let src = sources_json(&[("main.ink", "-> END\n")]);
        let json = compile_fragment("nope.ink", &src, "=== __eval_test ===\nHi.\n");
        let v: serde_json::Value = serde_json::from_str(&json).expect("valid json");
        assert_eq!(v["ok"], false, "{json}");
    }

    #[test]
    fn malformed_sources_json_reports_an_error_not_a_panic() {
        let json = compile_fragment("main.ink", "not json", "=== __eval_test ===\nHi.\n");
        let v: serde_json::Value = serde_json::from_str(&json).expect("valid json");
        assert_eq!(v["ok"], false, "{json}");
    }

    #[test]
    fn served_brink_toml_lints_deny_relevels_e014_and_blocks_fragment_compile() {
        // Precedent: brink-environment's
        // `brink_toml_lints_deny_relevels_e014_and_blocks_compile`. A
        // `brink.toml` served alongside the project's sources is discovered
        // by `compile_over_tree`'s `project::open` exactly as
        // `compile_project` would discover it — `[lints] E014 = "deny"`
        // must re-level a bare `~` line's E014 to Error and block the
        // fragment compile, not just the editor's project compile.
        //
        // Issue #1383: the diagnostic's *rendered* `severity` field — what
        // `diagnostic_to_js` (this file's real wasm boundary, not
        // `compile_project`'s own duplicate `to_js` closure in
        // `editor/mod.rs`) actually hands a consumer through this JSON — must
        // itself read `"Error"`, not just have `ok: false` and E014 present
        // among the diagnostics (the wrong-layer assertion #1383 calls out:
        // presence proves the compile failed, not that the *severity* a
        // consumer renders was promoted).
        let src = sources_json(&[
            ("brink.toml", "[lints]\nE014 = \"deny\"\n"),
            (
                "main.ink",
                "Hello.\n~\n-> start\n\n=== start ===\nHi.\n-> END\n",
            ),
        ]);
        let synthetic = "=== function __eval_test() ===\n~ return 1\n";
        let json = compile_fragment("main.ink", &src, synthetic);
        let v: serde_json::Value = serde_json::from_str(&json).expect("valid json");
        assert_eq!(v["ok"], false, "{json}");
        let warnings = v["warnings"].as_array();
        let e014 = warnings.and_then(|w| w.iter().find(|d| d["code"] == "E014"));
        assert!(
            e014.is_some(),
            "expected E014 among the surfaced diagnostics: {json}"
        );
        let e014 = e014.expect("checked above");
        assert_eq!(
            e014["severity"], "Error",
            "[lints] E014 = \"deny\" must promote diagnostic_to_js's rendered severity, not \
             just fail the compile: {json}"
        );
    }

    #[test]
    fn served_brink_toml_deny_warnings_promotes_e014_severity_through_fragment_compile() {
        // Sibling of the per-code test above, covering the other override
        // flavor named in issue #1383's title: `deny-warnings = true`
        // (rather than a specific code) must promote every ordinarily-
        // `Warning` diagnostic — again asserted on the actual `severity`
        // string `diagnostic_to_js` renders into the JSON a consumer reads,
        // not merely that the fragment compile failed.
        let src = sources_json(&[
            ("brink.toml", "[lints]\ndeny-warnings = true\n"),
            (
                "main.ink",
                "Hello.\n~\n-> start\n\n=== start ===\nHi.\n-> END\n",
            ),
        ]);
        let synthetic = "=== function __eval_test() ===\n~ return 1\n";
        let json = compile_fragment("main.ink", &src, synthetic);
        let v: serde_json::Value = serde_json::from_str(&json).expect("valid json");
        assert_eq!(v["ok"], false, "{json}");
        let warnings = v["warnings"].as_array();
        let e014 = warnings.and_then(|w| w.iter().find(|d| d["code"] == "E014"));
        assert!(
            e014.is_some(),
            "expected E014 among the surfaced diagnostics: {json}"
        );
        let e014 = e014.expect("checked above");
        assert_eq!(
            e014["severity"], "Error",
            "[lints] deny-warnings = true must promote diagnostic_to_js's rendered severity \
             for E014: {json}"
        );
    }

    // Issue #1387 (1/3): `compile_over_tree`/`project::open` dispatches on
    // `entry`'s extension (`brink_environment`'s `collect_sources` doc) —
    // every test above exercises the `.ink` branch only. `compile_fragment`
    // itself is dialect-agnostic (it just appends `synthetic_source` to
    // `entry`'s served content and recompiles), so a `.brink` native entry
    // should work identically; these two pin that it actually does, using
    // native `fn`/`flow` syntax rather than ink's `=== ===` knot syntax.
    //
    // Issue #1598 closed the reachability gap noted here previously:
    // `packages/wasm/src/index.ts`'s `StoryRunnerHandle.compileFragment`
    // (the only caller of `compile_fragment`, `evaluate()`'s Tier-1
    // fragment-compile step) now picks native (`fn`/`flow`) vs ink
    // (`=== ===`) wrap syntax from `project.entry`'s extension
    // (`evaluate-dispatch.ts`'s `isNativeEntry`/`expressionWrapSource`/
    // `contentWrapSource`), so a native-project embedder's Tier-1 fragment
    // eval actually reaches this primitive now — see
    // `packages/wasm/src/__tests__/evaluate-fragment-native.test.ts`.

    #[test]
    fn native_entry_expression_wrap_resolves_against_project_globals() {
        let src = sources_json(&[(
            "main.brink",
            "var gold = 5\n\nflow main() {\n  Hi. -> END\n}\n",
        )]);
        let synthetic = "fn __eval_test() {\n  return (gold + 1);\n}\n";
        let json = compile_fragment("main.brink", &src, synthetic);
        let v: serde_json::Value = serde_json::from_str(&json).expect("valid json");
        assert_eq!(v["ok"], true, "{json}");
        assert!(v["story_bytes"].is_array(), "{json}");
    }

    #[test]
    fn native_entry_content_wrap_interpolates_a_live_global() {
        let src = sources_json(&[(
            "main.brink",
            "var gold = 5\n\nflow main() {\n  Hi. -> END\n}\n",
        )]);
        let synthetic = "flow __eval_test() {\nYou have {gold} gold.\n}\n";
        let json = compile_fragment("main.brink", &src, synthetic);
        let v: serde_json::Value = serde_json::from_str(&json).expect("valid json");
        assert_eq!(v["ok"], true, "{json}");
        assert!(v["story_bytes"].is_array(), "{json}");
    }

    #[test]
    fn malformed_served_brink_toml_reports_an_error_not_a_panic() {
        // A discovered-but-unparsable `brink.toml` (bad `dialect` value) is
        // a `brink_compiler::CompileError::Blocked` — must be a
        // populated `error` string, never a panic, and never a
        // `story_bytes`/diagnostics result.
        let src = sources_json(&[
            ("brink.toml", "[project]\ndialect = \"sideways\"\n"),
            ("main.ink", "-> start\n\n=== start ===\nHi.\n-> END\n"),
        ]);
        let synthetic = "=== __eval_test ===\nHi.\n";
        let json = compile_fragment("main.ink", &src, synthetic);
        let v: serde_json::Value = serde_json::from_str(&json).expect("valid json");
        assert_eq!(v["ok"], false, "{json}");
        assert!(v["story_bytes"].is_null(), "{json}");
        assert!(
            v["error"].as_str().is_some_and(|e| !e.is_empty()),
            "expected a populated error string: {json}"
        );
    }
}

// ── Tier-1 fragment evaluation wasm tests (F5.1) ──────────────────────
//
// Exercise the full "mechanism B" composition end-to-end through the real
// exported API, exactly as `packages/wasm/src/index.ts`'s `evaluate()`
// composes it: `compile_fragment` (recompile project + synthetic symbol) →
// `StoryRunner::new` (fresh runner over the recompiled program) → `load`
// (seed from the live runner's `save()`) → `speculate` → `eval_function` /
// `go_to_path`+`advance`. Proves the fragment sees live state, the live
// runner is untouched, and both wrap shapes (expression / content) work.
#[cfg(all(test, target_arch = "wasm32"))]
mod tier1_fragment_wasm_tests {
    use super::compile_fragment;
    use crate::story_runner::StoryRunner;
    use wasm_bindgen::JsValue;
    use wasm_bindgen_test::wasm_bindgen_test;

    const SRC: &str = "VAR gold = 0\n-> start\n\n=== start ===\nHi.\n-> END\n";

    fn bytes(src: &str) -> Vec<u8> {
        let out = brink_compiler::compile("main.ink", |_path| Ok(src.to_owned()))
            .expect("test source compiles");
        let mut b = Vec::new();
        brink_format::write_inkb(&out.data, &mut b);
        b
    }

    fn runner(src: &str) -> StoryRunner {
        StoryRunner::new(&bytes(src))
            .ok()
            .expect("runner constructs")
    }

    fn sources_json(src: &str) -> String {
        serde_json::to_string(&serde_json::json!({ "main.ink": src })).expect("json")
    }

    #[wasm_bindgen_test]
    fn expression_fragment_sees_live_state_and_never_mutates_the_live_runner() {
        let live = runner(SRC);
        assert!(live.set_var("gold", &JsValue::from_f64(7.0)));

        let compiled = compile_fragment(
            "main.ink",
            &sources_json(SRC),
            "=== function __eval_test() ===\n~ return (gold + 1)\n",
        );
        let compiled: serde_json::Value = serde_json::from_str(&compiled).expect("valid json");
        assert_eq!(compiled["ok"], true, "{compiled}");
        let story_bytes: Vec<u8> = compiled["story_bytes"]
            .as_array()
            .expect("story_bytes array")
            .iter()
            .map(|b| b.as_u64().expect("byte") as u8)
            .collect();

        let fragment_runner = StoryRunner::new(&story_bytes).ok().expect("constructs");
        let save = live.save().ok().expect("save");
        fragment_runner.load(&save).ok().expect("load");

        let spec = fragment_runner.speculate("{}").ok().expect("speculate");
        let json = spec
            .eval_function("__eval_test", Vec::new())
            .ok()
            .expect("eval_function");
        let value: serde_json::Value = serde_json::from_str(&json).expect("valid json");
        assert_eq!(value["type"], "returned");
        assert_eq!(value["value"]["type"], "int");
        assert_eq!(
            value["value"]["value"], 8,
            "sees the live gold=7, +1; {json}"
        );

        // The live runner's own state is untouched by any of the above.
        let live_gold = live.get_var("gold");
        assert_eq!(live_gold.as_f64(), Some(7.0));
    }

    #[wasm_bindgen_test]
    fn content_fragment_produces_a_transcript_reflecting_live_state() {
        let live = runner(SRC);
        assert!(live.set_var("gold", &JsValue::from_f64(3.0)));

        let compiled = compile_fragment(
            "main.ink",
            &sources_json(SRC),
            "=== __eval_test ===\nYou have {gold} gold.\n",
        );
        let compiled: serde_json::Value = serde_json::from_str(&compiled).expect("valid json");
        assert_eq!(compiled["ok"], true, "{compiled}");
        let story_bytes: Vec<u8> = compiled["story_bytes"]
            .as_array()
            .expect("story_bytes array")
            .iter()
            .map(|b| b.as_u64().expect("byte") as u8)
            .collect();

        let fragment_runner = StoryRunner::new(&story_bytes).ok().expect("constructs");
        let save = live.save().ok().expect("save");
        fragment_runner.load(&save).ok().expect("load");

        let spec = fragment_runner.speculate("{}").ok().expect("speculate");
        spec.go_to_path("__eval_test").ok().expect("go_to_path");
        let line = spec.advance().ok().expect("advance");
        assert!(
            line.contains("You have 3 gold."),
            "transcript reflects the live-seeded global; got {line}"
        );
    }

    #[wasm_bindgen_test]
    fn fragment_that_compiles_as_neither_kind_is_a_diagnostic_not_a_panic() {
        let compiled = compile_fragment(
            "main.ink",
            &sources_json(SRC),
            "=== __eval_test ===\nYou have {totally_unknown_name} gold.\n",
        );
        let compiled: serde_json::Value = serde_json::from_str(&compiled).expect("valid json");
        assert_eq!(compiled["ok"], false, "{compiled}");
        assert!(
            compiled["warnings"]
                .as_array()
                .is_some_and(|w| !w.is_empty()),
            "{compiled}"
        );
    }
}

#[cfg(test)]
mod lines_table_of_tests {
    /// The static mirror must serve the same lines the runner-borne
    /// accessor serves, off nothing but `.inkb` bytes — the Program
    /// Explorer's Line tables view (#3339) runs before any story exists.
    #[test]
    fn serves_lines_off_raw_inkb_bytes() {
        let src = "=== greet ===\nHello there.\nA second line.\n-> END\n";
        let out = brink_compiler::compile("main.ink", |_p| Ok(src.to_owned())).expect("compiles");
        let mut bytes = Vec::new();
        brink_format::write_inkb(&out.data, &mut bytes);
        let json = super::lines_table_of(&bytes).expect("lines table");
        let parsed: serde_json::Value = serde_json::from_str(&json).expect("valid json");
        let scopes = parsed["scopes"].as_array().expect("scopes array");
        let greet = scopes
            .iter()
            .find(|s| s["name"].as_str() == Some("greet"))
            .expect("greet scope present");
        let lines = greet["lines"].as_array().expect("lines");
        assert_eq!(lines.len(), 2, "{lines:?}");
    }
}

/// Where the `.inkb` bytes go (#3339's Size view) — real on-disk section
/// sizes from the file's own offset table, not estimates.
///
/// `shipping` is EXACT: the same program re-serialized without its
/// `DebugInfo` section — what a release export produces — not
/// `total - debug`, which would miss the header entry the omitted section
/// no longer needs.
///
/// `line_scopes` splits the `LineTables` section by scope, each measured by
/// serializing that scope's table alone (minus the section's own count
/// prefix), so the numbers sum to the real section within framing bytes.
#[wasm_bindgen]
pub fn size_report_of(story_bytes: &[u8]) -> Result<String, JsError> {
    // Marshalling only — the accounting lives in `brink_ide::size_report`.
    let report = brink_ide::size_report::size_report_of(story_bytes)
        .map_err(|e| JsError::new(&format!("decode error: {e}")))?;
    serde_json::to_string(&report).map_err(|e| JsError::new(&format!("json error: {e}")))
}

#[cfg(test)]
mod size_report_tests {
    /// The Size view's numbers (#3339) must be REAL bytes: sections sum to
    /// the file (with the header), per-scope line tables sum to their
    /// section within framing, and `shipping` is an exact re-serialization
    /// without debug info — strictly smaller when debug info exists, and
    /// exactly the input when none does.
    #[test]
    fn sections_sum_to_the_file_and_shipping_is_exact() {
        let src = "=== k ===\nHello there.\n* [a] A. -> END\n* [b] B. -> END\n";
        let options = brink_compiler::OptionOverrides {
            debug_info: true,
            ..Default::default()
        };
        let out =
            brink_compiler::compile_with_options("main.ink", |_p| Ok(src.to_owned()), options)
                .expect("compiles");
        let mut bytes = Vec::new();
        brink_format::write_inkb(&out.data, &mut bytes);

        let json = super::size_report_of(&bytes).expect("report");
        let report: serde_json::Value = serde_json::from_str(&json).expect("valid json");

        let total = report["total"].as_u64().expect("total");
        assert_eq!(total, bytes.len() as u64);

        let header = report["header"].as_u64().expect("header");
        let section_sum: u64 = report["sections"]
            .as_array()
            .expect("sections")
            .iter()
            .map(|s| s["bytes"].as_u64().expect("bytes"))
            .sum();
        assert_eq!(
            header + section_sum,
            total,
            "sections + header must cover the file"
        );

        let debug = report["debug"].as_u64().expect("debug");
        assert!(debug > 0, "a debug compile carries a DebugInfo section");
        let shipping = report["shipping"].as_u64().expect("shipping");
        assert!(
            shipping < total,
            "shipping ({shipping}) must be smaller than a debug build ({total})"
        );

        // Per-scope line tables stay within their section.
        let line_section = report["sections"]
            .as_array()
            .expect("sections")
            .iter()
            .find(|s| s["kind"] == "LineTables")
            .expect("LineTables section")["bytes"]
            .as_u64()
            .expect("bytes");
        let scope_sum: u64 = report["line_scopes"]
            .as_array()
            .expect("line_scopes")
            .iter()
            .map(|s| s["bytes"].as_u64().expect("bytes"))
            .sum();
        assert!(scope_sum <= line_section, "{scope_sum} > {line_section}");
        assert!(
            report["line_scopes"]
                .as_array()
                .expect("line_scopes")
                .iter()
                .any(|s| s["name"] == "k"),
            "scopes are named by their stamped path"
        );
    }

    #[test]
    fn a_plain_compile_reports_itself_as_already_shipping() {
        let out = brink_compiler::compile("main.ink", |_p| Ok("Hi.\n-> END\n".to_owned()))
            .expect("compiles");
        let mut bytes = Vec::new();
        brink_format::write_inkb(&out.data, &mut bytes);
        let report: serde_json::Value =
            serde_json::from_str(&super::size_report_of(&bytes).expect("report")).expect("json");
        assert_eq!(report["debug"], 0);
        assert_eq!(report["shipping"], report["total"]);
    }
}

#[cfg(test)]
mod ink_json_tests {
    use super::compile_ink_json;

    fn compile(entry: &str, files: &serde_json::Value) -> serde_json::Value {
        let result = compile_ink_json(entry, &files.to_string());
        serde_json::from_str(&result).expect("valid JSON")
    }

    #[test]
    fn a_project_becomes_the_text_of_one_json_file() {
        let files = serde_json::json!({
            "main.ink": "INCLUDE there.ink\n-> there\n",
            "there.ink": "== there\nYou are there.\n-> END\n",
        });
        let result = compile("main.ink", &files);
        assert_eq!(result["ok"], true, "{result}");
        let text = result["ink_json"].as_str().expect("text");
        let story: serde_json::Value = serde_json::from_str(text).expect("valid JSON");
        assert_eq!(story["inkVersion"], 21);
        assert!(text.contains("^You are there."), "{text}");
    }

    /// In UTF-16, like every position this crate gives: `é` is two bytes.
    #[test]
    fn an_error_says_where_it_is() {
        let files = serde_json::json!({
            "main.ink": "INCLUDE other.ink\nHi.\n-> END\n",
            "other.ink": "== other\né -> nowhere\n",
        });
        let result = compile("main.ink", &files);
        assert_eq!(result["ok"], false, "{result}");
        assert!(result["ink_json"].is_null(), "{result}");
        let problem = &result["warnings"][0];
        assert_eq!(problem["code"], "E024", "{result}");
        assert_eq!(problem["file"], "other.ink");
        assert_eq!(
            (&problem["start"], &problem["end"]),
            (&14.into(), &21.into())
        );
    }

    #[test]
    fn a_warning_does_not_stop_it() {
        let tag = "Hello. #mood {true:\n  happy\n  } today\n-> END\n";
        let result = compile("main.ink", &serde_json::json!({ "main.ink": tag }));
        assert_eq!(result["ok"], true, "{result}");
        assert_eq!(result["warnings"][0]["code"], "E205", "{result}");
    }

    #[test]
    fn what_is_not_strict_ink_is_refused() {
        let native = serde_json::json!({ "main.brink": "flow main() {\n  Hi.\n  -> END\n}\n" });
        let dialect = serde_json::json!({
            "main.ink": "Hi.\n-> END\n",
            "brink.toml": "[project]\ndialect = \"brink\"\n",
        });
        for (entry, files) in [("main.brink", native), ("main.ink", dialect)] {
            let result = compile(entry, &files);
            assert_eq!(result["ok"], false, "{result}");
            let error = result["error"].as_str().unwrap_or_default();
            assert!(error.contains("`strict-ink`"), "{result}");
        }
    }

    #[test]
    fn bad_input_is_an_error() {
        let missing = compile("other.ink", &serde_json::json!({ "main.ink": "Hi.\n" }));
        assert!(missing["error"].is_string(), "{missing}");
        let garbage = compile("main.ink", &serde_json::json!([1]));
        assert!(garbage["error"].is_string(), "{garbage}");
    }
}
