//! Compile-time benchmark baseline (#498).
//!
//! Measures, with plain wall-clock medians, the numbers the scripting-substrate
//! phase 0 restructuring (#397/#499) is judged against (spec §6.3):
//!
//! 1. **Cold full-corpus compile** — every `tests/tier{1,2,3}/**/story.ink`
//!    through the public `brink_compiler::compile_path` entry (per-tier
//!    subtotals + grand total).
//! 2. **Studio-scale synthetic project, cold** — a deterministically generated
//!    50-file × 20-knot project compiled from memory via
//!    `brink_compiler::compile`.
//! 3. **Warm recompile after a one-line edit** — an open `LiveProject`, as
//!    every program keeps one, gets a one-line edit and is asked for its
//!    problems and then for the compiled story.
//! 4. **The same under `types = strict`**, which adds type inference.
//!
//! 5. **Diagnostic-heavy synthetic project** (issue #663, Wave-22
//!    reconciliation follow-up to FG-3 / PR #661): (2)-(4)'s project has no
//!    brink-extension syntax, no annotation content, and almost no
//!    diagnostics, so `validate`/`dialect_gate`/`annotations::check`'s
//!    per-file contributor split (FG-3) is only proven by pointer-identity
//!    tests, never by a wall-clock number a human can read off this bench.
//!    [`generate_diag_project`] is the same 50-file × 20-knot shape, but
//!    knot templates cycle through the original four plus three new ones:
//!    a `~ { … }` block exercising every `dialect_gate`-recognized
//!    expression form at once (`#[…]`/`#{…}` sigils, postfix indexing, a
//!    struct construction literal, field access, an unresolved stdlib
//!    call), an all-fallback choice set (`validate`'s E034), and content
//!    unreachable after a divert (`validate`'s E033) — plus, every
//!    [`DIAG_FN_STRIDE`]'th file, one annotated `function` knot
//!    (`int`/`string`/`List<L>`/`fn(T…): R` params + return, all
//!    *recognized* names) for `annotations::check`'s content-resolution
//!    walk. E033/E034 are warnings (never block compilation); the
//!    extension constructs and annotations are only `E051` errors under
//!    `StrictInk` — so this project compiles clean under `Dialect::Brink`
//!    (the `diag_cold` and `diag_warm` rows) and is reused, unmodified, as the "both
//!    dialects" comparison under `Dialect::StrictInk` (`diag_strict_ink`) — that leg
//!    only lists the problems: a strict-ink project
//!    with brink-extension content is *supposed* to fail compilation there,
//!    which is exactly the point (real `E051`s, not zero). `diag_unknown_annotations` is a
//!    small dedicated fixture with deliberately unrecognized annotation
//!    names, kept separate from that project because it must produce
//!    real `E061`s (an error), which would otherwise break that project's
//!    "compiles clean" invariant.
//!
//! 6. **`ProjectDb` stage profile** (issue #460): (3) reports the warm
//!    compile as one number, so it cannot say *where*
//!    a recompile's time goes. [`bench_projectdb_stage_profile`] splits both
//!    the cold and the warm pull along the query graph's own layer
//!    boundaries — resolutions / prelude / per-knot chunks / diagnostics /
//!    link / T2-3 effect inference / codegen — using public `ProjectDb`
//!    accessors and salsa's memoization, so each row is that layer's
//!    marginal cost. This is the profile #460 is gated on ("invest only if
//!    measured"); its conclusions are written up in
//!    `docs/compile-time-profile-findings.md`.
//!
//! Stability over rigor: medians of N runs (default 5), fixed deterministic
//! inputs, one stable greppable row per metric. Run with:
//!
//! ```sh
//! cargo run --release -p brink-test-harness --bin compile_bench [-- --runs N]
//! ```
#![expect(
    clippy::print_stdout,
    reason = "benchmark harness: the printed table is the product (same stance as the corpus report)"
)]

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Instant;

use brink_compiler::{DiagnosticCode, Dialect, OptionOverrides, TypePolicy};
use brink_db::{Change, LiveProject, ProjectDb};
use brink_ir::FileId;
use brink_source_tree::InMemory;

const DEFAULT_RUNS: usize = 5;

/// Synthetic project shape: `SYN_FILES` included files, `SYN_KNOTS` knots each.
const SYN_FILES: usize = 50;
const SYN_KNOTS: usize = 20;
/// The file that receives the one-line warm edit, and the knot inside it.
const EDIT_FILE: usize = 25;
const EDIT_KNOT: usize = 10;

/// Run count for [`bench_projectdb_stage_profile`], whatever `--runs` says.
const PROJECTDB_WARM_RUNS: usize = 10;

/// Every `DIAG_FN_STRIDE`th file in [`generate_diag_project`] gets one extra
/// annotated `function` knot appended — dense enough for `annotations::check`
/// (~10 functions × 4 annotated slots each across the 50-file project) to be
/// non-trivial, sparse enough that the project stays dominated by ordinary
/// content rather than becoming a degenerate all-annotations fixture.
const DIAG_FN_STRIDE: usize = 5;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let runs = parse_runs()?;
    let root = workspace_root();

    println!(
        "compile_bench | runs={runs} (median) | workspace={}",
        root.display()
    );
    println!("compile_bench | metric | detail | median_ms | runs_ms");

    bench_corpus_cold(&root, runs)?;

    let project = generate_project();
    let stats = project_stats(&project);
    verify_synthetic_compiles(&project)?;

    bench_synthetic_cold(&project, &stats, runs)?;
    let synthetic = |name, options, first_edit| WarmEdits {
        name,
        main: "main.ink",
        options,
        edited_file: format!("file_{EDIT_FILE:02}.ink"),
        edit: generate_file,
        first_edit,
    };
    synthetic("synthetic_warm", OptionOverrides::default(), 1).run(&project, runs)?;
    let strict = brink_options(Some(TypePolicy::Strict));
    synthetic("synthetic_warm_strict", strict.clone(), 1000).run(&project, runs)?;
    bench_projectdb_stage_profile(&project)?;

    let diag_project = generate_diag_project();
    verify_diag_compiles(&diag_project)?;
    bench_diag_cold(&diag_project, runs)?;
    let diag = |name, options, first_edit| WarmEdits {
        name,
        main: "diag_main.ink",
        options,
        edited_file: format!("diag_file_{EDIT_FILE:02}.ink"),
        edit: generate_diag_file,
        first_edit,
    };
    let brink = brink_options(None);
    diag("diag_warm", brink.clone(), 3000).run(&diag_project, runs)?;
    diag("diag_warm_strict", strict, 4000).run(&diag_project, runs)?;
    bench_problems_cold(
        "diag_strict_ink",
        &diag_project,
        "diag_main.ink",
        &OptionOverrides::default(),
        DiagnosticCode::E051,
        runs,
    )?;
    bench_problems_cold(
        "diag_unknown_annotations",
        &generate_unknown_annotation_project(),
        "unknown_annotations.ink",
        &brink,
        DiagnosticCode::E061,
        runs,
    )?;

    Ok(())
}

// ── CLI / environment ────────────────────────────────────────────────

fn parse_runs() -> Result<usize, String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.as_slice() {
        [] => Ok(DEFAULT_RUNS),
        [flag, value] if flag == "--runs" => value
            .parse::<usize>()
            .map_err(|e| format!("--runs {value}: {e}"))
            .and_then(|n| {
                if n == 0 {
                    Err("--runs must be >= 1".to_string())
                } else {
                    Ok(n)
                }
            }),
        other => Err(format!(
            "unsupported arguments: {} (only --runs N is supported)",
            other.join(" ")
        )),
    }
}

/// Workspace root, resolved from this crate's manifest dir
/// (`crates/internal/brink-test-harness` → three levels up).
fn workspace_root() -> PathBuf {
    let mut p = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    p.pop(); // brink-test-harness
    p.pop(); // internal
    p.pop(); // crates
    p
}

// ── Output ───────────────────────────────────────────────────────────

/// One stable, greppable row. `samples` are per-run wall times in ms.
fn row(metric: &str, detail: &str, samples: &[f64]) {
    let med = median(samples);
    let list = samples
        .iter()
        .map(|ms| format!("{ms:.1}"))
        .collect::<Vec<_>>()
        .join(", ");
    println!("compile_bench | {metric:<34} | {detail:<44} | {med:>10.1} | [{list}]");
}

fn median(samples: &[f64]) -> f64 {
    if samples.is_empty() {
        return 0.0;
    }
    let mut sorted = samples.to_vec();
    sorted.sort_by(f64::total_cmp);
    let mid = sorted.len() / 2;
    if sorted.len().is_multiple_of(2) {
        f64::midpoint(sorted[mid - 1], sorted[mid])
    } else {
        sorted[mid]
    }
}

fn ms(start: Instant) -> f64 {
    start.elapsed().as_secs_f64() * 1000.0
}

// ── 1. Cold full-corpus compile ──────────────────────────────────────

fn bench_corpus_cold(root: &Path, runs: usize) -> Result<(), String> {
    let tiers = ["tier1", "tier2", "tier3"];
    let mut cases_per_tier: Vec<Vec<PathBuf>> = Vec::new();
    for tier in &tiers {
        let dir = root.join("tests").join(tier);
        let mut cases = Vec::new();
        collect_story_ink(&dir, &mut cases);
        cases.sort();
        if cases.is_empty() {
            return Err(format!("no story.ink cases found under {}", dir.display()));
        }
        cases_per_tier.push(cases);
    }

    // ok/fail per tier is deterministic — count on the first run only.
    let mut ok_fail: Vec<(usize, usize)> = vec![(0, 0); tiers.len()];
    let mut tier_ms: Vec<Vec<f64>> = vec![Vec::new(); tiers.len()];
    let mut total_ms: Vec<f64> = Vec::new();

    for run in 0..runs {
        let mut run_total = 0.0;
        for (t, cases) in cases_per_tier.iter().enumerate() {
            let start = Instant::now();
            let mut ok = 0usize;
            let mut fail = 0usize;
            for case in cases {
                match brink_compiler::compile_path(&case.join("story.ink")) {
                    Ok(_) => ok += 1,
                    Err(_) => fail += 1,
                }
            }
            let elapsed = ms(start);
            tier_ms[t].push(elapsed);
            run_total += elapsed;
            if run == 0 {
                ok_fail[t] = (ok, fail);
            }
        }
        total_ms.push(run_total);
    }

    let mut grand_cases = 0usize;
    let mut grand_ok = 0usize;
    let mut grand_fail = 0usize;
    for (t, tier) in tiers.iter().enumerate() {
        let (ok, fail) = ok_fail[t];
        grand_cases += cases_per_tier[t].len();
        grand_ok += ok;
        grand_fail += fail;
        row(
            &format!("corpus_cold.{tier}"),
            &format!("cases={} ok={ok} fail={fail}", cases_per_tier[t].len()),
            &tier_ms[t],
        );
    }
    row(
        "corpus_cold.total",
        &format!("cases={grand_cases} ok={grand_ok} fail={grand_fail}"),
        &total_ms,
    );
    Ok(())
}

/// Recursively find directories containing `story.ink`, via the shared
/// [`brink_source_tree::Walk`] (issue #1433) — deterministic order, and the
/// ignored-directory policy applied by construction rather than by a
/// hand-written recursion that has to remember it. The caller sorts.
fn collect_story_ink(dir: &Path, out: &mut Vec<PathBuf>) {
    if dir.join("story.ink").is_file() {
        out.push(dir.to_path_buf());
    }
    for entry in brink_source_tree::Walk::new(dir).flatten() {
        if entry.is_dir() && entry.path().join("story.ink").is_file() {
            out.push(entry.into_path());
        }
    }
}

// ── 2. Studio-scale synthetic project ────────────────────────────────

/// Tiny deterministic PRNG (PCG-style LCG step) with a fixed constant seed.
/// No wall-clock or OS entropy anywhere: the generated project is
/// byte-identical on every run, on every machine.
struct Lcg(u64);

impl Lcg {
    fn new() -> Self {
        Self(0x5EED_0498_CAFE_F00D)
    }

    fn next(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        self.0 >> 33
    }

    fn pick(&mut self, lo: usize, hi: usize) -> usize {
        lo + usize::try_from(self.next()).unwrap_or(0) % (hi - lo + 1)
    }
}

const WORDS: [&str; 24] = [
    "lantern", "harbor", "signal", "vault", "ember", "cipher", "meadow", "static", "orchard",
    "beacon", "drift", "hollow", "ledger", "murmur", "quarry", "relay", "sable", "tundra",
    "vesper", "wharf", "zenith", "gable", "isthmus", "keel",
];

fn sentence(rng: &mut Lcg, min_words: usize, max_words: usize) -> String {
    let n = rng.pick(min_words, max_words);
    let mut words = Vec::with_capacity(n);
    for i in 0..n {
        let w = WORDS[rng.pick(0, WORDS.len() - 1)];
        if i == 0 {
            let mut chars = w.chars();
            let first = chars.next().map(|c| c.to_ascii_uppercase());
            words.push(first.into_iter().chain(chars).collect::<String>());
        } else {
            words.push(w.to_string());
        }
    }
    let mut s = words.join(" ");
    s.push('.');
    s
}

/// Generate the whole synthetic project as `path → source`.
///
/// `main.ink` INCLUDEs `file_00.ink` … `file_49.ink`; each file declares a few
/// VARs and 20 knots cycling through four templates (text-only, var-mutation +
/// divert, choices + gather, inline conditional) so the content mix resembles
/// a real studio project rather than a single degenerate construct.
fn generate_project() -> BTreeMap<String, String> {
    let mut files = BTreeMap::new();
    for f in 0..SYN_FILES {
        files.insert(format!("file_{f:02}.ink"), generate_file(f, 0));
    }

    let mut main = String::from("// Synthetic studio-scale project — generated, deterministic.\n");
    for f in 0..SYN_FILES {
        let _ = writeln!(main, "INCLUDE file_{f:02}.ink");
    }
    main.push_str("VAR main_counter = 0\n");
    main.push_str("The opening line of the synthetic project. # generated\n");
    main.push_str("~ main_counter = main_counter + 1\n");
    main.push_str("-> k00_00\n");
    files.insert("main.ink".to_string(), main);
    files
}

/// Generate one included file. `revision > 0` inserts one extra text line into
/// knot `EDIT_KNOT` of `EDIT_FILE` — the "one-line edit" for warm runs.
fn generate_file(f: usize, revision: u64) -> String {
    // Seed the RNG per file so a one-line edit to file N never changes any
    // other file, and never changes the rest of file N either.
    let mut rng = Lcg::new();
    for _ in 0..=f {
        rng.next();
    }

    let mut s = format!("// Generated file {f:02}.\n");
    for v in 0..3 {
        let _ = writeln!(s, "VAR var_f{f:02}_{v} = {}", rng.pick(0, 9));
    }
    s.push('\n');

    for k in 0..SYN_KNOTS {
        let _ = writeln!(s, "=== k{f:02}_{k:02} ===");
        if revision > 0 && f == EDIT_FILE && k == EDIT_KNOT {
            let _ = writeln!(s, "A revised line, edit number {revision}.");
        }
        let next = if k + 1 < SYN_KNOTS {
            format!("-> k{f:02}_{:02}", k + 1)
        } else {
            "-> DONE".to_string()
        };
        match (f * SYN_KNOTS + k) % 4 {
            0 => {
                // Text-heavy knot.
                for _ in 0..rng.pick(3, 5) {
                    s.push_str(&sentence(&mut rng, 5, 11));
                    s.push('\n');
                }
                s.push_str("-> DONE\n");
            }
            1 => {
                // Var mutation + divert chain.
                s.push_str(&sentence(&mut rng, 4, 8));
                s.push('\n');
                let _ = writeln!(s, "~ var_f{f:02}_0 = var_f{f:02}_0 + 1");
                let _ = writeln!(s, "The counter reads {{var_f{f:02}_0}} at this point.");
                s.push_str(&next);
                s.push('\n');
            }
            2 => {
                // Choices + gather.
                s.push_str(&sentence(&mut rng, 4, 8));
                s.push('\n');
                let _ = writeln!(s, "* [{}]", sentence(&mut rng, 2, 4));
                let _ = writeln!(s, "    {}", sentence(&mut rng, 4, 8));
                let _ = writeln!(s, "* [{}]", sentence(&mut rng, 2, 4));
                let _ = writeln!(s, "    {} # aside", sentence(&mut rng, 4, 8));
                let _ = writeln!(s, "- {}", sentence(&mut rng, 3, 6));
                s.push_str(&next);
                s.push('\n');
            }
            _ => {
                // Inline conditional.
                let _ = writeln!(
                    s,
                    "{{var_f{f:02}_1 > 4: {}|{}}}",
                    sentence(&mut rng, 3, 5),
                    sentence(&mut rng, 3, 5)
                );
                s.push_str(&next);
                s.push('\n');
            }
        }
        s.push('\n');
    }
    s
}

struct ProjectStats {
    files: usize,
    knots: usize,
    lines: usize,
    bytes: usize,
}

fn project_stats(project: &BTreeMap<String, String>) -> ProjectStats {
    ProjectStats {
        files: project.len(),
        knots: SYN_FILES * SYN_KNOTS,
        lines: project.values().map(|s| s.lines().count()).sum(),
        bytes: project.values().map(String::len).sum(),
    }
}

fn read_from(project: &BTreeMap<String, String>) -> impl FnMut(&str) -> Result<String, io::Error> {
    move |path: &str| {
        project.get(path).cloned().ok_or_else(|| {
            io::Error::new(io::ErrorKind::NotFound, format!("not in project: {path}"))
        })
    }
}

/// The synthetic project must compile clean — a project full of errors would
/// measure the diagnostic path, not the compile path.
fn verify_synthetic_compiles(project: &BTreeMap<String, String>) -> Result<(), String> {
    match brink_compiler::compile("main.ink", read_from(project)) {
        Ok(output) => {
            println!(
                "compile_bench | synthetic.verify | ok warnings={}",
                output.warnings.len()
            );
            Ok(())
        }
        Err(e) => {
            let detail = match &e {
                brink_compiler::CompileError::Diagnostics(diags) => diags
                    .iter()
                    .take(5)
                    .map(|d| format!("{}: {}", d.path, d.message))
                    .collect::<Vec<_>>()
                    .join("; "),
                other => other.to_string(),
            };
            Err(format!("synthetic project failed to compile: {detail}"))
        }
    }
}

fn bench_synthetic_cold(
    project: &BTreeMap<String, String>,
    stats: &ProjectStats,
    runs: usize,
) -> Result<(), String> {
    let mut samples = Vec::with_capacity(runs);
    for _ in 0..runs {
        let start = Instant::now();
        brink_compiler::compile("main.ink", read_from(project))
            .map_err(|e| format!("synthetic compile failed mid-benchmark: {e}"))?;
        samples.push(ms(start));
    }
    row(
        "synthetic_cold.compile",
        &format!(
            "files={} knots={} lines={} bytes={}",
            stats.files, stats.knots, stats.lines, stats.bytes
        ),
        &samples,
    );
    Ok(())
}

// ── 3 and 4. Warm recompile after a one-line edit ─────────────────────

/// Settings with the brink dialect, and `types` if given.
fn brink_options(types: Option<TypePolicy>) -> OptionOverrides {
    OptionOverrides {
        dialect: Some(Dialect::Brink),
        types,
        ..OptionOverrides::default()
    }
}

/// Open a project held in memory.
fn open(
    project: &BTreeMap<String, String>,
    main: &str,
    options: &OptionOverrides,
) -> Result<LiveProject, String> {
    let files = InMemory::new(project.clone());
    brink_compiler::project::open(&files, main, options).map_err(|e| format!("open {main}: {e}"))
}

/// A one-line edit to an open project, again and again.
struct WarmEdits<'a> {
    /// The start of the rows' names.
    name: &'a str,
    main: &'a str,
    options: OptionOverrides,
    edited_file: String,
    /// The file's text after the edit with this number.
    edit: fn(usize, u64) -> String,
    /// The number of the first edit, so that no two benchmarks compile the same
    /// text.
    first_edit: u64,
}

impl WarmEdits<'_> {
    /// Reported rows:
    /// - `edit` — telling the project about the edit
    /// - `problems` — every problem after it, as an editor shows them
    /// - `compile` — the story after that
    /// - `total`
    fn run(&self, project: &BTreeMap<String, String>, runs: usize) -> Result<(), String> {
        let mut live = open(project, self.main, &self.options)?;
        // Not measured: the first time works out everything.
        std::hint::black_box(live.all_diagnostics());
        brink_compiler::project::compile(&live).map_err(|e| format!("{}: {e}", self.name))?;

        let (mut edits, mut problems) = (Vec::new(), Vec::new());
        let (mut compiles, mut totals) = (Vec::new(), Vec::new());
        for number in (self.first_edit..).take(runs) {
            let change = Change::Edited {
                path: self.edited_file.clone(),
                text: (self.edit)(EDIT_FILE, number),
            };
            let start = Instant::now();
            live.apply([change]);
            edits.push(ms(start));

            let asked = Instant::now();
            std::hint::black_box(live.all_diagnostics());
            problems.push(ms(asked));

            let asked = Instant::now();
            let output = brink_compiler::project::compile(&live)
                .map_err(|e| format!("{} after an edit: {e}", self.name))?;
            compiles.push(ms(asked));
            totals.push(ms(start));
            std::hint::black_box(&output.data);
        }
        for (stage, detail, samples) in [
            ("edit", "a one-line edit to an open project", &edits),
            ("problems", "every problem after it", &problems),
            ("compile", "the story after that", &compiles),
            ("total", "from the edit to the story", &totals),
        ] {
            row(&format!("{}.{stage}", self.name), detail, samples);
        }
        Ok(())
    }
}

// ── 8. ProjectDb stage profile (issue #460) ──────────────────────────

/// Where the `ProjectDb` compile path's time actually goes, cold and warm —
/// the measurement issue #460 asks for before any further incremental
/// investment ("invest only if measured"). (6) reports `story_data()` as one
/// opaque number; this row set splits it along the query graph's own layer
/// boundaries, using only public `ProjectDb` accessors and salsa's own
/// memoization to attribute cost: each pull below is timed *after* its
/// dependencies are already memoized, so its time is that layer's marginal
/// cost, not a cumulative total.
///
/// Pull order (dependency order through `story_data_query`):
/// 1. `resolutions_index()` — layer 0-2: parse + HIR lowering of every file,
///    symbol index, resolutions.
/// 2. `lir_prelude_decls()` — FG-4e's whole-project prelude (globals, lists,
///    externals, struct shapes).
/// 3. every `knot_chunk(file, k)` — FG-4d's per-knot LIR chunk memos, the
///    unit a per-def incremental path reuses. Reported with the knot count so
///    the per-knot marginal cost is readable off the row.
/// 4. `story_data()` — the remainder: the diagnostics gate, the link phase
///    that assembles chunks into one `lir::Program`, codegen, effect rows.
///
/// Warm rows repeat the same pulls after a one-line body edit to a single
/// knot of a single file, on the same long-lived db — so a row that stays
/// large warm is work the incremental layer is *not* saving.
fn bench_projectdb_stage_profile(project: &BTreeMap<String, String>) -> Result<(), String> {
    let mut db = ProjectDb::new();
    for (path, source) in project {
        db.set_file(path, source.clone());
    }
    db.set_entry("main.ink")
        .ok_or_else(|| "stage profile setup: set_entry(main.ink) failed".to_string())?;

    report_cold_stage_rows(&profile_pulls(&db, &[]));

    // Warm: one-line body edit to a single knot, then the same pulls.
    let edit_path = format!("file_{EDIT_FILE:02}.ink");
    let mut resolutions = Vec::with_capacity(PROJECTDB_WARM_RUNS);
    let mut prelude = Vec::with_capacity(PROJECTDB_WARM_RUNS);
    let mut chunks = Vec::with_capacity(PROJECTDB_WARM_RUNS);
    let mut diagnostics = Vec::with_capacity(PROJECTDB_WARM_RUNS);
    let mut link = Vec::with_capacity(PROJECTDB_WARM_RUNS);
    let mut effects = Vec::with_capacity(PROJECTDB_WARM_RUNS);
    let mut story_data = Vec::with_capacity(PROJECTDB_WARM_RUNS);
    let mut totals = Vec::with_capacity(PROJECTDB_WARM_RUNS);

    // Offset from every other bench's revision counter.
    let mut revision: u64 = 5000;
    let mut dirty: Vec<FileId> = Vec::new();
    for _ in 0..PROJECTDB_WARM_RUNS {
        revision += 1;
        db.update_file(&edit_path, generate_file(EDIT_FILE, revision));
        if dirty.is_empty() {
            dirty = db
                .file_id(&edit_path)
                .map(|id| vec![id])
                .ok_or_else(|| format!("stage profile: {edit_path} missing after edit"))?;
        }
        let warm = profile_pulls(&db, &dirty);
        resolutions.push(warm.resolutions);
        prelude.push(warm.prelude);
        chunks.push(warm.chunks);
        diagnostics.push(warm.diagnostics);
        link.push(warm.link);
        effects.push(warm.effects);
        story_data.push(warm.story_data);
        totals.push(warm.total());
    }

    row(
        "projectdb_warm.resolutions_index",
        "re-parse edited file + symbol index + resolve",
        &resolutions,
    );
    row(
        "projectdb_warm.prelude_decls",
        "FG-4e prelude (decl-HIR cutoff should hold)",
        &prelude,
    );
    row(
        "projectdb_warm.edited_file_knot_chunks",
        &format!("chunks of the edited file only (knots={SYN_KNOTS})"),
        &chunks,
    );
    row(
        "projectdb_warm.diagnostics",
        "analysis diagnostics + suppression partition",
        &diagnostics,
    );
    row(
        "projectdb_warm.link",
        "lir_lowering link: chunks -> one lir::Program",
        &link,
    );
    row(
        "projectdb_warm.effect_inference",
        "T2-3 effects(def) fixpoint over every inferable def",
        &effects,
    );
    row(
        "projectdb_warm.story_data_rest",
        "codegen emit + effect-row assembly",
        &story_data,
    );
    row("projectdb_warm.total", "sum of stages", &totals);
    Ok(())
}

/// The cold half of [`bench_projectdb_stage_profile`]'s table. Cold rows are
/// single-sample by construction: a db is cold exactly once, so there is no
/// second run to take a median over.
fn report_cold_stage_rows(cold: &PullMs) {
    let knots = cold.knot_count;
    row(
        "projectdb_cold.resolutions_index",
        "parse + HIR + symbol index + resolve",
        &[cold.resolutions],
    );
    row(
        "projectdb_cold.prelude_decls",
        "FG-4e prelude: globals/lists/externals/shapes",
        &[cold.prelude],
    );
    row(
        "projectdb_cold.knot_chunks",
        &format!("FG-4d per-knot LIR chunk memos (knots={knots})"),
        &[cold.chunks],
    );
    row(
        "projectdb_cold.diagnostics",
        "analysis diagnostics + suppression partition",
        &[cold.diagnostics],
    );
    row(
        "projectdb_cold.link",
        "lir_lowering link: chunks -> one lir::Program",
        &[cold.link],
    );
    row(
        "projectdb_cold.effect_inference",
        "T2-3 effects(def) fixpoint over every inferable def",
        &[cold.effects],
    );
    row(
        "projectdb_cold.story_data_rest",
        "codegen emit + effect-row assembly",
        &[cold.story_data],
    );
    row("projectdb_cold.total", "sum of stages", &[cold.total()]);
}

/// One pass of the [`bench_projectdb_stage_profile`] pull sequence.
struct PullMs {
    resolutions: f64,
    prelude: f64,
    chunks: f64,
    diagnostics: f64,
    link: f64,
    effects: f64,
    story_data: f64,
    knot_count: usize,
}

impl PullMs {
    fn total(&self) -> f64 {
        self.resolutions
            + self.prelude
            + self.chunks
            + self.diagnostics
            + self.link
            + self.effects
            + self.story_data
    }
}

/// Time the four pulls in dependency order. `chunk_files` restricts the
/// per-knot chunk pulls to those files (the warm case pulls only the edited
/// file's chunks — the untouched files' memos are what the incremental layer
/// is supposed to be keeping); an empty slice means every file.
fn profile_pulls(db: &ProjectDb, chunk_files: &[FileId]) -> PullMs {
    let start = Instant::now();
    let resolved = db.resolutions_index();
    let resolutions = ms(start);
    std::hint::black_box(&resolved);

    let start = Instant::now();
    let decls = db.lir_prelude_decls();
    let prelude = ms(start);
    std::hint::black_box(&decls);

    let files: Vec<FileId> = if chunk_files.is_empty() {
        db.file_ids().collect()
    } else {
        chunk_files.to_vec()
    };
    let knot_counts: Vec<(FileId, usize)> = files
        .iter()
        .map(|&id| (id, db.hir(id).map_or(0, |h| h.knots.len())))
        .collect();
    let knot_count = knot_counts.iter().map(|&(_, n)| n).sum();

    let start = Instant::now();
    for &(id, n) in &knot_counts {
        for k in 0..n {
            let chunk = db.knot_chunk(id, u32::try_from(k).unwrap_or(u32::MAX));
            std::hint::black_box(&chunk);
        }
    }
    let chunks = ms(start);

    let start = Instant::now();
    let errors = db.has_errors();
    let diagnostics = ms(start);
    std::hint::black_box(errors);

    let start = Instant::now();
    let lir = db.lir_product();
    let link = ms(start);
    std::hint::black_box(&lir);

    // T2-3 effect inference (#862): `story_data_query` populates the
    // `EffectRows` section by pulling `effects(def)` for every inferable def,
    // so pull them here first — what stays in `story_data` afterwards is
    // codegen emit plus the row assembly itself, not the fixpoint.
    let defs = brink_analyzer::inferable_defs_from_index(&db.symbol_index());
    let start = Instant::now();
    for &def in &defs {
        std::hint::black_box(db.effects(def));
    }
    let effects = ms(start);

    let start = Instant::now();
    let product = db.story_data();
    let story_data = ms(start);
    std::hint::black_box(&product);

    PullMs {
        resolutions,
        prelude,
        chunks,
        diagnostics,
        link,
        effects,
        story_data,
        knot_count,
    }
}

// ── 7. Diagnostic-heavy synthetic project (issue #663) ───────────────

/// Same 50-file × 20-knot shape as [`generate_project`], generated by the
/// same seeded-per-file [`Lcg`] discipline (a one-line edit to file N never
/// changes any other file), but knot templates cycle through *seven* shapes
/// instead of four: the original text/mutation/choices/conditional mix,
/// plus a brink-extension-heavy `~ { … }` block, an all-fallback choice set,
/// and unreachable-after-divert content. Declares one project-wide `STRUCT`
/// and `LIST` (needed for the struct-literal/`List<L>` content above and the
/// annotated function knots below) once, in `diag_main.ink`.
///
/// Every [`DIAG_FN_STRIDE`]th file also gets one annotated `function` knot —
/// `int`/`string`/`List<Signals>`/`fn(int): string` param + return
/// annotations, every name recognized so `annotations::check` resolves them
/// without flagging `E061` (the whole point: this project must compile
/// clean under `Dialect::Brink` — see the module doc's item 7 for why
/// unknown-name `E061` content lives in a separate dedicated fixture,
/// [`generate_unknown_annotation_project`]).
fn generate_diag_project() -> BTreeMap<String, String> {
    let mut files = BTreeMap::new();
    for f in 0..SYN_FILES {
        files.insert(format!("diag_file_{f:02}.ink"), generate_diag_file(f, 0));
    }

    let mut main =
        String::from("// Diagnostic-heavy synthetic project (#663) — generated, deterministic.\n");
    main.push_str("STRUCT Beacon = #{\n    level: int,\n    label: string,\n}\n\n");
    main.push_str("LIST Signals = active, idle, alarm\n\n");
    for f in 0..SYN_FILES {
        let _ = writeln!(main, "INCLUDE diag_file_{f:02}.ink");
    }
    main.push_str("VAR diag_main_counter = 0\n");
    main.push_str("The opening line of the diagnostic-heavy synthetic project. # generated\n");
    main.push_str("~ diag_main_counter = diag_main_counter + 1\n");
    main.push_str("-> dk00_00\n");
    files.insert("diag_main.ink".to_string(), main);
    files
}

/// Generate one included diagnostic-heavy file. `revision > 0` inserts the
/// same one-line warm edit as [`generate_file`], at the same
/// ([`EDIT_FILE`], [`EDIT_KNOT`]) coordinates, into whichever template that
/// knot happens to carry.
fn generate_diag_file(f: usize, revision: u64) -> String {
    let mut rng = Lcg::new();
    for _ in 0..=f {
        rng.next();
    }

    let mut s = format!("// Generated diagnostic-heavy file {f:02}.\n");
    for v in 0..3 {
        let _ = writeln!(s, "VAR var_f{f:02}_{v} = {}", rng.pick(0, 9));
    }
    s.push('\n');

    for k in 0..SYN_KNOTS {
        let _ = writeln!(s, "=== dk{f:02}_{k:02} ===");
        if revision > 0 && f == EDIT_FILE && k == EDIT_KNOT {
            let _ = writeln!(s, "A revised line, edit number {revision}.");
        }
        let next = if k + 1 < SYN_KNOTS {
            format!("-> dk{f:02}_{:02}", k + 1)
        } else {
            "-> DONE".to_string()
        };
        match (f * SYN_KNOTS + k) % 7 {
            0 => {
                // Text-heavy knot (same shape as generate_file's arm 0).
                for _ in 0..rng.pick(3, 5) {
                    s.push_str(&sentence(&mut rng, 5, 11));
                    s.push('\n');
                }
                s.push_str("-> DONE\n");
            }
            1 => {
                // Var mutation + divert chain.
                s.push_str(&sentence(&mut rng, 4, 8));
                s.push('\n');
                let _ = writeln!(s, "~ var_f{f:02}_0 = var_f{f:02}_0 + 1");
                let _ = writeln!(s, "The counter reads {{var_f{f:02}_0}} at this point.");
                s.push_str(&next);
                s.push('\n');
            }
            2 => {
                // Choices + gather.
                s.push_str(&sentence(&mut rng, 4, 8));
                s.push('\n');
                let _ = writeln!(s, "* [{}]", sentence(&mut rng, 2, 4));
                let _ = writeln!(s, "    {}", sentence(&mut rng, 4, 8));
                let _ = writeln!(s, "* [{}]", sentence(&mut rng, 2, 4));
                let _ = writeln!(s, "    {} # aside", sentence(&mut rng, 4, 8));
                let _ = writeln!(s, "- {}", sentence(&mut rng, 3, 6));
                s.push_str(&next);
                s.push('\n');
            }
            3 => {
                // Inline conditional.
                let _ = writeln!(
                    s,
                    "{{var_f{f:02}_1 > 4: {}|{}}}",
                    sentence(&mut rng, 3, 5),
                    sentence(&mut rng, 3, 5)
                );
                s.push_str(&next);
                s.push('\n');
            }
            4 => push_diag_extension_block(&mut s, f, &next),
            5 => push_diag_fallback_choice(&mut s, &mut rng, &next),
            _ => push_diag_unreachable_after_divert(&mut s, &mut rng, &next),
        }
        s.push('\n');
    }

    if f.is_multiple_of(DIAG_FN_STRIDE) {
        push_diag_annotated_function(&mut s, f);
    }

    s
}

/// Brink-extension block: `~ { … }` containing a `#[…]` array sigil, a
/// `#{…}` map sigil, postfix indexing, an unresolved stdlib call (`len`), a
/// struct construction literal, and field access — every `dialect_gate`-
/// recognized expression form `dialect_gate`'s module doc lists except
/// `#fn(…)`/`ref`/module directives, which have their own dedicated corpora
/// already and aren't per-knot-body shaped.
///
/// Field access is deliberately `beacons[0].level` (an `Index` base), not
/// `beacon.level` (a bare temp base) — the latter lowers to a multi-segment
/// `Path` rather than `Expr::FieldAccess`, which under `types = strict`
/// resolves through `ty_of_def` to the *base's own* `Ty::Struct(..)` instead
/// of `Ty::Unknown`, so unifying it against an `int` sibling in the same
/// arithmetic expression folds to `Ty::Conflicted` (`E066`) — a real
/// `infer::body` gap discovered while building this fixture, reported
/// separately (issue #663's scope is bench tooling, not analyzer fixes).
/// The `Index`-based form here goes through the real `Expr::FieldAccess`
/// arm, which correctly returns `Ty::Unknown` — safe to unify with anything.
fn push_diag_extension_block(s: &mut String, f: usize, next: &str) {
    s.push_str("~ {\n");
    s.push_str("    temp local_items = #[1, 2, 3]\n");
    s.push_str("    temp local_map = #{\"first\": 1, \"second\": 2}\n");
    s.push_str("    temp idx = local_items[0]\n");
    s.push_str("    temp count = len(local_items)\n");
    s.push_str(
        "    temp beacons = #[Beacon#{level: 1, label: \"a\"}, Beacon#{level: 2, label: \"b\"}]\n",
    );
    s.push_str("    temp picked = beacons[0].level\n");
    let _ = writeln!(
        s,
        "    var_f{f:02}_0 = var_f{f:02}_0 + idx + count + local_map[\"first\"] + picked"
    );
    s.push_str("}\n");
    let _ = writeln!(s, "The beacon counter now reads {{var_f{f:02}_0}}.");
    s.push_str(next);
    s.push('\n');
}

/// All-fallback choice set — `validate::validate`'s E034 (warning, never
/// blocks compilation).
fn push_diag_fallback_choice(s: &mut String, rng: &mut Lcg, next: &str) {
    s.push_str(&sentence(rng, 4, 8));
    s.push('\n');
    s.push_str("* ->\n");
    let _ = writeln!(s, "    {}", sentence(rng, 3, 6));
    let _ = writeln!(s, "- {}", sentence(rng, 3, 6));
    s.push_str(next);
    s.push('\n');
}

/// Unreachable-after-divert — `validate::validate`'s E033 (warning, never
/// blocks compilation). The divert transfers control before the trailing
/// sentence, which is why this is *safe* dead code, not a broken divert
/// chain.
fn push_diag_unreachable_after_divert(s: &mut String, rng: &mut Lcg, next: &str) {
    s.push_str(&sentence(rng, 4, 8));
    s.push('\n');
    s.push_str(next);
    s.push('\n');
    s.push_str(&sentence(rng, 3, 6));
    s.push('\n');
}

/// One annotated `function` knot per [`DIAG_FN_STRIDE`]'th file —
/// `int`/`string`/`List<Signals>`/`fn(int): string` param + return
/// annotations, every name recognized (see [`generate_diag_project`]'s doc
/// for why unrecognized names live in a separate fixture).
fn push_diag_annotated_function(s: &mut String, f: usize) {
    let _ = writeln!(
        s,
        "=== function diag_sig_{f:02}(count: int, label: string, items: List<Signals>, \
         transform: fn(int): string): string ==="
    );
    s.push_str("~ {\n");
    s.push_str("    if count > 0 {\n");
    s.push_str("        return label\n");
    s.push_str("    }\n");
    s.push_str("    return \"none\"\n");
    s.push_str("}\n\n");
}

/// The diagnostic-heavy project must still compile clean under
/// `Dialect::Brink` (E033/E034 warnings expected and fine — see the module
/// doc's item 7) — a project full of *errors* would measure the diagnostic
/// path, not the compile path, same rationale as
/// [`verify_synthetic_compiles`].
fn verify_diag_compiles(project: &BTreeMap<String, String>) -> Result<(), String> {
    let options = OptionOverrides {
        dialect: Some(Dialect::Brink),
        ..OptionOverrides::default()
    };
    match brink_compiler::compile_with_options("diag_main.ink", read_from(project), options) {
        Ok(output) => {
            println!(
                "compile_bench | diag.verify | ok warnings={}",
                output.warnings.len()
            );
            if output.warnings.is_empty() {
                return Err(
                    "diag project compiled with zero warnings — expected E033/E034 from its \
                     structural-edge-case knots, so validate isn't being exercised"
                        .to_string(),
                );
            }
            Ok(())
        }
        Err(e) => {
            let detail = match &e {
                brink_compiler::CompileError::Diagnostics(diags) => diags
                    .iter()
                    .take(5)
                    .map(|d| format!("{}: {}", d.path, d.message))
                    .collect::<Vec<_>>()
                    .join("; "),
                other => other.to_string(),
            };
            Err(format!("diag project failed to compile: {detail}"))
        }
    }
}

fn bench_diag_cold(project: &BTreeMap<String, String>, runs: usize) -> Result<(), String> {
    let options = OptionOverrides {
        dialect: Some(Dialect::Brink),
        ..OptionOverrides::default()
    };
    let mut samples = Vec::with_capacity(runs);
    for _ in 0..runs {
        let start = Instant::now();
        brink_compiler::compile_with_options("diag_main.ink", read_from(project), options.clone())
            .map_err(|e| format!("diag compile failed mid-benchmark: {e}"))?;
        samples.push(ms(start));
    }
    row(
        "diag_cold.compile",
        "brink dialect, gradual types",
        &samples,
    );
    Ok(())
}

/// The time to open a project and list every problem in it, when it has errors
/// of one kind on purpose.
fn bench_problems_cold(
    name: &str,
    project: &BTreeMap<String, String>,
    main: &str,
    options: &OptionOverrides,
    code: DiagnosticCode,
    runs: usize,
) -> Result<(), String> {
    let mut samples = Vec::with_capacity(runs);
    let mut errors = 0usize;
    for _ in 0..runs {
        let start = Instant::now();
        let problems = open(project, main, options)?.all_diagnostics();
        samples.push(ms(start));
        errors = problems
            .iter()
            .filter(|problem| problem.diagnostic.code == code)
            .count();
    }
    let detail = format!("open and list every problem, {} x {errors}", code.as_str());
    row(name, &detail, &samples);
    if errors == 0 {
        return Err(format!("{name}: there should be {} errors", code.as_str()));
    }
    Ok(())
}

/// Dedicated fixture with deliberately unrecognized type-annotation names —
/// kept separate from [`generate_diag_project`] because it must produce real
/// `E061`s (an error), which would otherwise break that project's "compiles
/// clean" invariant. `annotations::check` only runs under `Dialect::Brink`
/// (see its module doc), so every case here is also exercised for real.
fn generate_unknown_annotation_project() -> BTreeMap<String, String> {
    let mut files = BTreeMap::new();
    let body = "\
// Dedicated fixture (issue #663): deliberately unknown type names so
// annotations::check's E061 path fires for real.
Root text, never reached by anything below. # generated
-> DONE

=== function bogus_leaf(x: Frobnicator): int ===
~ {
    return 0
}

=== function bogus_generic(items: List<NotDeclared>): int ===
~ {
    return 0
}

=== function bogus_fn_component(cb: fn(Bogus): AlsoBogus): int ===
~ {
    return 0
}
"
    .to_string();
    files.insert("unknown_annotations.ink".to_string(), body);
    files
}
