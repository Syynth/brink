// Tests for scripts/ci-plan.mjs. Node's built-in test runner; `pnpm
// test:scripts` runs this in CI's `frontend` job, before `pnpm install`, on
// every PR whatever the plan says.
//
// Three parts:
//   1. The planner: what a given diff runs and skips.
//   2. The declarations against the code: crate closures against `cargo
//      metadata`, and every `-p` in a job's commands against its entry.
//   3. ci.yml: every job is planned or exempt by name, and is wired so that a
//      missing plan runs it.

import { execFileSync } from "node:child_process";
import { existsSync, readFileSync } from "node:fs";
import { dirname, join, normalize } from "node:path";
import { describe, it } from "node:test";
import assert from "node:assert/strict";

import { ALWAYS_RUN, CI_JOBS, INERT, RUNS_EVERYTHING, crateDirs, encodeSkip, jobInputs, plan } from "./ci-plan.mjs";
import { REPO_ROOT, workspaceCrates } from "./wasm-inputs.mjs";

const ALL = Object.keys(CI_JOBS);
const run = (...files) => plan(files).run;
const tracked = (...args) =>
  execFileSync("git", ["ls-files", "-z", ...args], { cwd: REPO_ROOT, encoding: "utf8" }).split("\0").filter(Boolean);

describe("plan", () => {
  it("runs only the gpui job for the native studio and its docs", () => {
    assert.deepEqual(run("crates/brink-gpui/app/src/main.rs", "docs/gpui-studio-spec.md"), ["gpui"]);
  });

  it("runs nothing for prose alone", () => {
    assert.deepEqual(run("docs/decision-log.md", ".changeset/a.md", "CLAUDE.md"), []);
  });

  it("runs only the frontend jobs for a studio change", () => {
    assert.deepEqual(run("packages/studio-ui/src/index.ts"), ["wasm", "frontend", "e2e"]);
  });

  it("runs every job a core crate reaches, the native studio included", () => {
    assert.deepEqual(run("crates/internal/brink-ir/src/lib.rs"), ALL.filter((id) => id !== "fuzz"));
    assert.deepEqual(run("crates/internal/brink-format/src/lib.rs"), ALL);
  });

  it("does not run the frontend for a crate the wasm does not build", () => {
    const ids = run("crates/bevy-brink/src/lib.rs");
    assert.ok(ids.includes("determinism-law") && ids.includes("book"));
    for (const id of ["wasm", "frontend", "e2e", "gpui", "fuzz"]) assert.ok(!ids.includes(id), id);
  });

  it("runs the Rust suites for documents they read as data", () => {
    // Found by tracing the suite: brink-test-harness compiles the book's
    // fences, and brink-ir and the harness both read the diagnostic pages.
    for (const file of ["docs/book/src/a.md", "docs/diagnostics/E001.md"]) {
      assert.ok(run(file).includes("test"), file);
    }
  });

  it("runs every job for a file nothing recognises", () => {
    assert.deepEqual(run("some-new-tool.toml"), ALL);
    assert.deepEqual(run("crates/internal/deleted-crate/src/lib.rs"), ALL);
    assert.deepEqual(run("docs/decision-log.md", "some-new-tool.toml"), ALL);
  });

  it("runs every job when CI's own behaviour changes", () => {
    for (const file of RUNS_EVERYTHING) {
      assert.deepEqual(run(file.endsWith("/") ? `${file}x/action.yml` : file), ALL, file);
    }
  });

  it("names the file that made a job run", () => {
    assert.equal(plan(["CLAUDE.md", "assets/brand/x.svg"]).because.frontend, "assets/brand/x.svg");
  });

  it("matches a directory entry only at its boundary", () => {
    assert.deepEqual(run("crates/brink-gpui-extras/src/lib.rs"), ALL);
  });
});

describe("encodeSkip", () => {
  it("delimits both ends, so one id is never found inside another", () => {
    const text = encodeSkip(["test-all-features", "wasm-test"]);
    assert.equal(text, ",test-all-features,wasm-test,");
    assert.ok(!text.includes(",test,") && !text.includes(",wasm,"));
  });

  it("is empty when nothing is skipped", () => assert.equal(encodeSkip([]), ""));
});

describe("declarations", () => {
  it("names only paths that exist", () => {
    // A renamed directory would otherwise stop counting without a sound.
    const entries = [...INERT, ...RUNS_EVERYTHING, ...ALL.flatMap((id) => CI_JOBS[id].paths ?? [])];
    for (const entry of new Set(entries)) assert.ok(existsSync(join(REPO_ROOT, entry)), entry);
  });

  it("follows dependencies exactly as far as `cargo metadata` does, or further", (t) => {
    let metadata;
    try {
      const text = execFileSync("cargo", ["metadata", "--format-version", "1", "--no-deps", "--offline"], {
        cwd: REPO_ROOT,
        encoding: "utf8",
        maxBuffer: 1 << 28,
        stdio: ["ignore", "pipe", "ignore"],
      });
      metadata = JSON.parse(text);
    } catch (error) {
      // CI always has cargo, so a failure to run it there is not a skip.
      assert.ok(!process.env.CI, `cargo metadata should run in CI: ${error.message}`);
      t.skip("cargo is not available");
      return;
    }
    const packages = new Map(metadata.packages.map((p) => [p.name, p]));
    const known = workspaceCrates();
    assert.deepEqual([...known.keys()].sort(), [...packages.keys()].sort());

    for (const [id, job] of Object.entries(CI_JOBS)) {
      if (!Array.isArray(job.crates)) continue;
      const expected = new Set();
      const queue = job.crates.map((name) => [name, Boolean(job.dev)]);
      const done = new Set();
      while (queue.length > 0) {
        const [name, dev] = queue.pop();
        if (done.has(`${name} ${dev}`)) continue;
        done.add(`${name} ${dev}`);
        expected.add(known.get(name));
        for (const dep of packages.get(name).dependencies) {
          if (packages.has(dep.name) && (dev || dep.kind !== "dev")) queue.push([dep.name, false]);
        }
      }
      const actual = crateDirs(job);
      for (const dir of expected) assert.ok(actual.includes(dir), `${id} misses ${dir}`);
    }
  });

  it("claims every file a crate names by a relative path out of `crates/`", () => {
    // `include_str!("../../../docs/x")` and test helpers alike. Resolved from
    // both the file and its crate, since the literal does not say which. A
    // path to the repo root itself (`"../../.."`, joined further at runtime)
    // names nothing to check; those reads came from tracing.
    const dirs = [...workspaceCrates().values()];
    const claimed = jobInputs(CI_JOBS.test);
    const missed = [];
    for (const file of tracked("crates/*.rs")) {
      const crate = dirs.find((dir) => file.startsWith(`${dir}/`));
      if (!crate) continue;
      for (const [, literal] of readFileSync(join(REPO_ROOT, file), "utf8").matchAll(/"\/?((?:\.\.\/){2,}[^"\s]+)"/g)) {
        for (const from of [dirname(file), crate]) {
          const path = normalize(join(from, literal));
          if (path === "." || path.startsWith("..") || path.startsWith("crates") || !existsSync(join(REPO_ROOT, path))) continue;
          if (!claimed.some((entry) => `${path}/`.startsWith(entry) || path === entry)) missed.push(`${file}: ${path}`);
        }
      }
    }
    assert.deepEqual(missed, [], "add these directories to RUST_TEST_DATA in scripts/ci-plan.mjs");
  });
});

/** The package name in `<dir>/Cargo.toml`. */
const manifestName = (dir) => readFileSync(join(REPO_ROOT, dir, "Cargo.toml"), "utf8").match(/^name = "([^"]+)"/m)?.[1];

/** ci.yml's jobs as `id -> text`, comments dropped. */
function workflowJobs() {
  const text = readFileSync(join(REPO_ROOT, ".github/workflows/ci.yml"), "utf8");
  const lines = text.slice(text.indexOf("\njobs:\n") + 7).split("\n").filter((line) => !/^\s*#/.test(line));
  const jobs = new Map();
  let id;
  for (const line of lines) {
    const header = line.match(/^ {2}([A-Za-z0-9_-]+):$/);
    if (header) jobs.set((id = header[1]), "");
    else if (id) jobs.set(id, `${jobs.get(id)}${line}\n`);
  }
  return jobs;
}

describe("ci.yml", () => {
  const jobs = workflowJobs();
  const runsUnless = (id) => `!contains(needs.plan.outputs.skip, ',${id},')`;

  it("has an entry in the plan, or a reason not to, for every job", () => {
    assert.deepEqual([...jobs.keys()].sort(), [...ALL, ...Object.keys(ALWAYS_RUN)].sort());
  });

  for (const id of ALL) {
    it(`runs \`${id}\` unless the plan says to skip it`, () => {
      const body = jobs.get(id);
      assert.match(body, /^ {4}needs: (plan|\[plan, [^\]]+\])$/m);
      // The job's own `if:` has to be exactly this. The default `success()`
      // would skip the job when `plan` fails, and that reads as a pass.
      const condition = id === "frontend" ? "${{ !cancelled() }}" : `\${{ !cancelled() && ${runsUnless(id)} }}`;
      assert.equal(body.match(/^ {4}if: (.*)$/m)?.[1], condition);
    });
  }

  it("keeps the repo-wide guards outside the plan, and the frontend's own work inside it", () => {
    const steps = jobs.get("frontend").split(/^ {6}- /m).slice(1);
    const planned = (step) => step.includes(`if: \${{ ${runsUnless("frontend")} }}`);
    const find = (text) => steps.filter((step) => step.includes(text));
    assert.ok(!planned(find("cargo --version")[0]), "the script tests need the toolchain");
    assert.ok(steps.indexOf(find("cargo --version")[0]) < steps.indexOf(find("test:scripts")[0]));
    for (const text of ["test:scripts", "test:setup-dev", "test:refresh-lockfiles"]) {
      assert.equal(find(text).length, 1, text);
      assert.ok(!planned(find(text)[0]), `${text} must always run`);
    }
    for (const step of [...find("wasm-packages"), ...find("pnpm install"), ...find("pnpm --filter")]) {
      assert.ok(planned(step), step);
    }
  });

  it("declares every crate a job's cargo commands name", () => {
    for (const [id, job] of Object.entries(CI_JOBS)) {
      if (job.crates === "workspace") continue;
      const body = jobs.get(id);
      // gpui's commands run in its own workspace, all of which it declares.
      if (id !== "gpui") assert.doesNotMatch(body, /cargo \w+ --workspace/, `${id} builds the whole workspace`);
      const declared = [...(job.crates ?? []), ...(job.manifests ?? []).map(manifestName)];
      for (const [, name] of body.matchAll(/\s-p ([a-z0-9-]+)/g)) {
        assert.ok(declared.includes(name), `${id} runs \`-p ${name}\` but does not declare it`);
      }
    }
  });
});
