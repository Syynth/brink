// Tests for scripts/wasm-inputs.mjs. Node's built-in test runner, like the
// other scripts/*.test.mjs: `pnpm test:scripts` runs this in CI's `frontend`
// job before `pnpm install`, so it depends on nothing installed.
//
// Two halves:
//   1. A synthetic workspace, edited one file at a time: every edit that
//      reaches the wasm must move the hash, and the ones that cannot must not.
//   2. The real repo's crate closure, against `cargo metadata`'s own answer.

import { execFileSync } from "node:child_process";
import { mkdirSync, mkdtempSync, rmSync, utimesSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, relative } from "node:path";
import { after, describe, it } from "node:test";
import assert from "node:assert/strict";

import {
  REPO_ROOT,
  dependencyTables,
  externalCrates,
  newestWasmInput,
  pathCrateClosure,
  wasmInputsHash,
  wasmSourceDirs,
} from "./wasm-inputs.mjs";
import { WASM_PACKAGES } from "./check-wasm-pkg.mjs";

const scratch = [];
after(() => {
  for (const dir of scratch) rmSync(dir, { recursive: true, force: true });
});

const lockPackage = (name, version, deps = [], external = true) =>
  [
    "[[package]]",
    `name = "${name}"`,
    `version = "${version}"`,
    ...(external ? ['source = "registry+https://example.invalid"', `checksum = "sum-${name}-${version}"`] : []),
    ...(deps.length ? ["dependencies = [", ...deps.map((d) => ` "${d}",`), "]"] : []),
    "",
  ].join("\n");

/** web -> core (normal), web -> harness (dev only); `app` stands apart. */
const BASE = {
  "Cargo.toml": "[workspace]\n",
  "rust-toolchain.toml": 'channel = "1"\n',
  ".cargo/config.toml": "[target]\n",
  "Cargo.lock": [
    "version = 4\n",
    lockPackage("app", "0.1.0", ["only-app"], false),
    lockPackage("core", "0.1.0", ["serde"], false),
    lockPackage("harness", "0.1.0", ["only-harness"], false),
    lockPackage("web", "0.1.0", ["core", "harness", "dup 2.0.0"], false),
    lockPackage("dup", "1.0.0"),
    lockPackage("dup", "2.0.0"),
    lockPackage("only-app", "1.0.0"),
    lockPackage("only-harness", "1.0.0"),
    lockPackage("serde", "1.0.0", ["serde_core"]),
    lockPackage("serde_core", "1.0.0"),
  ].join("\n"),
  "crates/web/Cargo.toml":
    '[package]\nname = "web"\ndescription = "not app"\n[dependencies]\ncore = { workspace = true }\n' +
    "[dev-dependencies]\nharness = { workspace = true }\n",
  "crates/web/src/lib.rs": "// web\n",
  "crates/web/src/tests/mod.rs": "// a module, not cargo's tests/\n",
  "crates/web/tests/integration/main.rs": "// test\n",
  "crates/web/www/pkg/web.wasm": "output\n",
  "crates/internal/core/Cargo.toml": '[package]\nname = "core"\n',
  "crates/internal/core/src/lib.rs": "// core\n",
  "crates/internal/core/std/prelude.brink": "embedded\n",
  "crates/internal/harness/Cargo.toml": '[package]\nname = "harness"\n',
  "crates/internal/harness/src/lib.rs": "// harness\n",
  "crates/app/Cargo.toml": '[package]\nname = "app"\n[dependencies]\ncore = { workspace = true }\n',
  "crates/app/src/lib.rs": "// app\n",
};

function repoWith(edits = {}) {
  const root = mkdtempSync(join(tmpdir(), "wasm-inputs-"));
  scratch.push(root);
  for (const [path, text] of Object.entries({ ...BASE, ...edits })) {
    mkdirSync(dirname(join(root, path)), { recursive: true });
    writeFileSync(join(root, path), text);
  }
  return root;
}

const hashOf = (edits) => wasmInputsHash("crates/web", repoWith(edits));

describe("wasmInputsHash", () => {
  it("is the same for two identical trees in different places", () => {
    assert.equal(hashOf(), hashOf());
  });

  for (const path of [
    "crates/web/src/lib.rs",
    "crates/web/src/tests/mod.rs",
    "crates/web/Cargo.toml",
    "crates/internal/core/src/lib.rs",
    "crates/internal/core/std/prelude.brink",
    "Cargo.toml",
    "rust-toolchain.toml",
    ".cargo/config.toml",
  ]) {
    it(`moves when ${path} changes`, () => {
      assert.notEqual(hashOf({ [path]: `${BASE[path]}# edited\n` }), hashOf());
    });
  }

  it("moves when a file is added to a crate it builds", () => {
    assert.notEqual(hashOf({ "crates/internal/core/src/new.rs": "" }), hashOf());
  });

  it("moves when a transitive external dependency changes version", () => {
    const lock = BASE["Cargo.lock"].replaceAll("sum-serde_core-1.0.0", "sum-other");
    assert.notEqual(hashOf({ "Cargo.lock": lock }), hashOf());
  });

  for (const path of [
    "crates/app/src/lib.rs",
    "crates/internal/harness/src/lib.rs",
    "crates/web/tests/integration/main.rs",
    "crates/web/www/pkg/web.wasm",
  ]) {
    it(`does not move when ${path} changes`, () => {
      assert.equal(hashOf({ [path]: `${BASE[path]}// edited\n` }), hashOf());
    });
  }

  it("does not move when a dependency only another crate uses changes", () => {
    const lock = BASE["Cargo.lock"].replaceAll("sum-only-app-1.0.0", "sum-other");
    assert.equal(hashOf({ "Cargo.lock": lock }), hashOf());
  });

  it("refuses a directory that is not a workspace crate", () => {
    assert.throws(() => wasmInputsHash("crates/nope", repoWith()), /not a workspace crate/);
  });
});

describe("externalCrates", () => {
  it("resolves a version-qualified lock entry to that version only", () => {
    const found = externalCrates(BASE["Cargo.lock"], ["web"]);
    assert.deepEqual(found, ["dup 2.0.0 sum-dup-2.0.0"]);
  });
});

describe("dependencyTables", () => {
  it("keeps normal, build and target tables, headers included, and drops dev ones", () => {
    const kept = dependencyTables(
      [
        "[package]\nname = 'in-package'",
        "[dependencies]\na = '1' # in-comment",
        "[dependencies.header-only]\npath = 'x'",
        "[build-dependencies]\nb = '1'",
        "[target.'cfg(unix)'.dependencies]\nc = '1'",
        "[target.'cfg(unix)'.dev-dependencies]\nd1 = '1'",
        "[dev-dependencies]\nd2 = '1'",
        "[dev-dependencies.d3]\npath = 'x'",
      ].join("\n"),
    );
    for (const name of ["a =", "header-only", "b =", "c ="]) assert.ok(kept.includes(name), name);
    for (const name of ["in-package", "in-comment", "d1", "d2", "d3"]) assert.ok(!kept.includes(name), name);
  });
});

describe("newestWasmInput", () => {
  it("is the newest input's mtime, ignoring files that are not inputs", () => {
    const root = repoWith();
    const stamp = (path, seconds) => utimesSync(join(root, path), seconds, seconds);
    for (const path of Object.keys(BASE)) stamp(path, 1_000);
    stamp("crates/internal/core/std/prelude.brink", 2_000);
    stamp("crates/app/src/lib.rs", 9_000);
    stamp("crates/web/www/pkg/web.wasm", 9_000);
    assert.equal(newestWasmInput("crates/web", root), 2_000_000);
  });
});

describe("the real repo", () => {
  // `--no-deps --offline` reads manifests only: no registry, no network.
  let metadata;
  try {
    metadata = JSON.parse(
      execFileSync("cargo", ["metadata", "--no-deps", "--offline", "--format-version", "1"], {
        cwd: REPO_ROOT,
        encoding: "utf8",
        maxBuffer: 1 << 28,
        stdio: ["ignore", "pipe", "ignore"],
      }),
    );
  } catch {
    metadata = undefined;
  }
  // CI always has cargo, so there a failure to run it must not read as a skip.
  const skip = metadata === undefined && !process.env.CI ? "cargo is not available" : false;

  for (const { crateDir } of WASM_PACKAGES) {
    it(`${crateDir}'s crate closure matches cargo metadata`, { skip }, () => {
      assert.ok(metadata, "cargo metadata should run in CI");
      const byName = new Map(metadata.packages.map((p) => [p.name, p]));
      const root = metadata.packages.find((p) => dirname(p.manifest_path) === join(REPO_ROOT, crateDir));
      const expected = new Set();
      const queue = [root.name];
      while (queue.length > 0) {
        const name = queue.pop();
        if (expected.has(name)) continue;
        expected.add(name);
        for (const dep of byName.get(name).dependencies) {
          if (dep.kind !== "dev" && dep.path && byName.has(dep.name)) queue.push(dep.name);
        }
      }
      assert.deepEqual(pathCrateClosure(crateDir), [...expected].sort());
      assert.deepEqual(
        wasmSourceDirs(crateDir),
        [...expected].sort().map((n) => relative(REPO_ROOT, dirname(byName.get(n).manifest_path))),
      );
    });
  }
});
