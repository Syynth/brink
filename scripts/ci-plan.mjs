// Which jobs of `.github/workflows/ci.yml` can this change affect?
//
// ci.yml's `plan` job runs this first and hands the answer to the others as
// one output, `skip`: `,check,test,`. A job is skipped only when its own id is
// in that list, so an empty or missing list (this script crashed, the `plan`
// job never ran) runs everything.
//
// `CI_JOBS` below declares what each job TESTS: crates by name, plus the files
// it reads that belong to no crate. Everything a crate depends on is worked
// out from the manifests, so a new dependency needs no edit here.
//
// ⚠ The failure that matters is UNDER-declaring: branch protection counts a
// skipped required check as passing, so a missed input lets a change merge
// untested. Hence:
//
//   - A changed file nothing here recognises runs EVERY job. `INERT` is the
//     list of files known to affect none, and it is meant to stay short.
//   - Anything that decides how CI itself runs (`RUNS_EVERYTHING`) runs it all.
//   - Only pull requests are planned. A push to `main` runs every job, so a
//     wrong skip surfaces on the merge commit rather than never.
//   - A whole crate directory counts, tests, benches and README included.
//
// What this cannot see is a test that starts reading a new directory OUTSIDE
// the crates by building the path at runtime (`root.join("docs")`). The lists
// here came from tracing every file the Rust and frontend suites opened
// (2026-12-22), and `scripts/ci-plan.test.mjs` catches the literal
// `"../../docs/…"` form. When you add such a read, add its directory here.
//
// Usage: node scripts/ci-plan.mjs [<base> <head>]   (default HEAD^1 HEAD,
// which on a pull request's merge commit is exactly the PR's own diff)

import { execFileSync } from "node:child_process";
import { appendFileSync, existsSync, readFileSync, realpathSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

import { REPO_ROOT, dependencyTables, workspaceCrates } from "./wasm-inputs.mjs";

/** Read by every cargo command in the root workspace. A trailing `/` is a directory. */
const CARGO = ["Cargo.toml", "Cargo.lock", "rust-toolchain.toml", ".cargo/"];

/** The corpus, and the documents and sources Rust tests read as data. */
const RUST_TEST_DATA = [
  "tests/",
  "docs/diagnostics/",
  "docs/book/",
  "benchmarks/stories/",
  "packages/wasm-types/",
  "packages/brink-studio/src/stories/",
];

/** Every crate in the root workspace. */
const WORKSPACE = "workspace";

/**
 * The pnpm workspace, tested against the two wasm packages. Every package is
 * one unit: the suites reach across packages by relative path and scan each
 * other's sources, so a finer split would be a guess.
 */
const FRONTEND = {
  crates: ["brink-web", "brink-prose"],
  paths: [
    ...CARGO,
    "packages/",
    "scripts/",
    "package.json",
    "pnpm-lock.yaml",
    "pnpm-workspace.yaml",
    "assets/brand/",
    "tests/dialect_fixtures/",
  ],
};

/**
 * ci.yml job id -> what it reads.
 *
 *   crates    crates it builds; their dependencies are followed.
 *   manifests directories of crates outside the root workspace; likewise.
 *   dev       follow the named crates' dev-dependencies too (a `cargo test`).
 *   paths     anything else, as exact files or `dir/` prefixes.
 */
export const CI_JOBS = {
  check: { crates: WORKSPACE, paths: CARGO },
  "inkjs-sanction": {
    crates: ["brink-test-harness"],
    dev: true,
    paths: [...CARGO, ...RUST_TEST_DATA, "tools/inkjs-oracle/"],
  },
  "wasm-test": { crates: ["brink-web"], dev: true, paths: CARGO },
  test: { crates: WORKSPACE, paths: [...CARGO, ...RUST_TEST_DATA] },
  "test-bench-counters": {
    crates: ["brink-runtime", "bevy-brink", "bevy-brink-derive"],
    dev: true,
    paths: [...CARGO, ...RUST_TEST_DATA, "clippy.toml"],
  },
  "test-all-features": { crates: WORKSPACE, paths: [...CARGO, ...RUST_TEST_DATA] },
  "static-checks": {
    crates: WORKSPACE,
    // README.md and LICENSE go into the packages this lists.
    paths: [
      ...CARGO,
      "clippy.toml",
      "rustfmt.toml",
      "README.md",
      "LICENSE",
      "scripts/check-release-order.mjs",
    ],
  },
  fuzz: {
    manifests: [
      "crates/internal/brink-syntax/fuzz",
      "crates/internal/brink-syntax-native/fuzz",
      "crates/internal/brink-format/fuzz",
      "crates/brink-runtime/fuzz",
    ],
    paths: CARGO,
  },
  "determinism-law": { crates: ["bevy-brink"], dev: true, paths: CARGO },
  book: {
    crates: [
      "brink-runtime",
      "brink-compiler",
      "brink-format",
      "brink-intl",
      "bevy-brink",
      "brink-project-config",
    ],
    // `bevy-brink`'s examples are included in the pages and compiled as
    // doctests, so its dev-dependencies count.
    dev: true,
    paths: [...CARGO, "docs/book/"],
  },
  // `wasm` only exists to feed the two below it.
  wasm: FRONTEND,
  // The job always runs: `pnpm test:scripts` scans the whole repo. Its
  // install, typecheck and vitest steps are what this entry decides.
  frontend: FRONTEND,
  e2e: FRONTEND,
  gpui: {
    manifests: ["crates/brink-gpui/model", "crates/brink-gpui/shell", "crates/brink-gpui/app"],
    dev: true,
    // The root manifest: the path crates inherit their dependencies from it.
    paths: ["crates/brink-gpui/", "Cargo.toml", "rust-toolchain.toml", ".cargo/", "clippy.toml", "rustfmt.toml"],
  },
};

/** ci.yml jobs that never skip, with the reason. */
export const ALWAYS_RUN = {
  plan: "decides the others",
  "studio-changeset-guard": "reads the diff itself; seconds",
  deny: "its advisory database changes without us; about a minute",
  "e2e-gate": "reports E2E's result under a stable name",
};

/** A change here runs every job. */
export const RUNS_EVERYTHING = [
  ".github/workflows/ci.yml",
  ".github/actions/",
  "scripts/ci-plan.mjs",
  "scripts/wasm-inputs.mjs",
];

/**
 * Files that affect no planned job. Everything here is still covered by the
 * repo-wide script guards in `frontend`, which always run, or by a workflow of
 * its own.
 */
export const INERT = [
  // Prose. The two directories tests read are declared above, which wins.
  "docs/",
  "CLAUDE.md",
  ".claude/",
  ".changeset/",
  // Editor and git settings.
  ".gitignore",
  ".githooks/",
  ".zed/",
  "design/",
  // Other workflows: release.yml, satellites.yml, benchmarks.yml, …
  ".github/",
  "benchmarks/",
  "tools/",
  "release-plz.toml",
  // `deny` always runs, and is the only reader.
  "deny.toml",
  "justfile",
];

const matches = (path, entry) => (entry.endsWith("/") ? path.startsWith(entry) : path === entry);
const matchesAny = (path, entries) => entries.some((entry) => matches(path, entry));

/**
 * Repo-relative directories of every root-workspace crate the given ones
 * build, plus the given manifests' own directories. Dev-dependencies are
 * followed from the starting crates only, as cargo does.
 */
export function crateDirs({ crates = [], manifests = [], dev = false }, repoRoot = REPO_ROOT) {
  const known = workspaceCrates(repoRoot);
  if (crates === WORKSPACE) return [...known.values()].sort();

  const dirs = new Set(manifests);
  const seen = new Set();
  const queue = [];
  const follow = (dir, options) => {
    const manifest = join(repoRoot, dir, "Cargo.toml");
    if (!existsSync(manifest)) throw new Error(`[ci-plan] no manifest at ${dir}/Cargo.toml`);
    const text = dependencyTables(readFileSync(manifest, "utf8"), options);
    for (const token of text.match(/[A-Za-z0-9_-]+/g) ?? []) {
      if (known.has(token)) queue.push(token);
    }
  };
  for (const name of crates) {
    if (!known.has(name)) throw new Error(`[ci-plan] ${name} is not a workspace crate`);
    dirs.add(known.get(name));
    follow(known.get(name), { dev });
  }
  for (const dir of manifests) follow(dir, { dev });
  while (queue.length > 0) {
    const name = queue.pop();
    if (seen.has(name)) continue;
    seen.add(name);
    dirs.add(known.get(name));
    follow(known.get(name), { dev: false });
  }
  return [...dirs].sort();
}

/** Every path entry a job reads: its own `paths`, plus its crates' directories. */
export function jobInputs(job, repoRoot = REPO_ROOT) {
  return [...(job.paths ?? []), ...crateDirs(job, repoRoot).map((dir) => `${dir}/`)];
}

/**
 * Plan one change. `run` and `skip` partition the planned job ids; `because`
 * maps each job that runs to the first file that made it.
 */
export function plan(changedFiles, { jobs = CI_JOBS, repoRoot = REPO_ROOT } = {}) {
  const ids = Object.keys(jobs);
  const inputs = new Map(ids.map((id) => [id, jobInputs(jobs[id], repoRoot)]));
  const because = {};
  for (const file of changedFiles) {
    let readers = ids.filter((id) => matchesAny(file, inputs.get(id)));
    if (matchesAny(file, RUNS_EVERYTHING)) readers = ids;
    else if (readers.length === 0 && !matchesAny(file, INERT)) readers = ids;
    for (const id of readers) because[id] ??= file;
  }
  return {
    run: ids.filter((id) => id in because),
    skip: ids.filter((id) => !(id in because)),
    because,
  };
}

/** The `skip` output's encoding: `,a,b,`, so ci.yml can test for `,a,`. */
export const encodeSkip = (skip) => (skip.length > 0 ? `,${skip.join(",")},` : "");

function git(args) {
  return execFileSync("git", ["-c", "core.quotepath=off", ...args], { cwd: REPO_ROOT, encoding: "utf8" });
}

/** Both sides of a rename count, hence `--no-renames`. */
export function changedFiles(base, head) {
  return git(["diff", "--name-only", "--no-renames", "-z", base, head]).split("\0").filter(Boolean);
}

function main() {
  const [base, head] = process.argv.slice(2);
  const event = process.env.GITHUB_EVENT_NAME;
  const summary = [];
  let skip = [];

  if (!base && event && event !== "pull_request") {
    summary.push(`Every job runs: this is a \`${event}\`, and only pull requests are planned.`);
  } else if (!base && git(["rev-list", "--parents", "-n", "1", "HEAD"]).trim().split(" ").length !== 3) {
    // Without GitHub's merge commit, HEAD^1 is just the previous commit, and
    // the diff would miss the rest of the PR.
    summary.push("Every job runs: HEAD is not a merge commit, so the change cannot be read from it.");
  } else {
    const files = changedFiles(base ?? "HEAD^1", head ?? "HEAD");
    const result = plan(files);
    skip = result.skip;
    summary.push(`${files.length} changed files: ${result.run.length} jobs run, ${skip.length} skipped.`, "");
    summary.push("| Job | |", "|---|---|");
    for (const id of result.run) summary.push(`| ${id} | runs, for \`${result.because[id].replaceAll("|", "\\|")}\` |`);
    for (const id of skip) summary.push(`| ${id} | skipped |`);
  }

  console.log(summary.join("\n"));
  if (process.env.GITHUB_STEP_SUMMARY) appendFileSync(process.env.GITHUB_STEP_SUMMARY, `${summary.join("\n")}\n`);
  if (process.env.GITHUB_OUTPUT) appendFileSync(process.env.GITHUB_OUTPUT, `skip=${encodeSkip(skip)}\n`);
}

const invokedDirectly = (() => {
  if (!process.argv[1]) return false;
  try {
    return realpathSync(fileURLToPath(import.meta.url)) === realpathSync(process.argv[1]);
  } catch {
    return false;
  }
})();
if (invokedDirectly) main();
