// What does a `wasm-pack build <crate>` actually READ?
//
// Two consumers need the same answer:
//
//   - `.github/actions/wasm-packages` keys its cache of the wasm-pack output
//     on `wasmInputsHash()`, so a CI job whose change cannot affect the wasm
//     restores it instead of spending ~6 minutes rebuilding it;
//   - `packages/brink-desktop/scripts/ensure-wasm.mjs` compares the built pkg
//     against `wasmSourceDirs()` only, so editing a crate brink-web does not
//     depend on (brink-gpui, brink-cli, bevy-brink) no longer costs a rebuild.
//
// ⚠ The failure that matters is UNDER-counting: a missed input serves a stale
// wasm to a green CI run. So every approximation here errs the other way:
//
//   - Path crates are found by looking for a workspace crate's name anywhere in
//     a manifest's non-dev dependency tables, rather than by parsing TOML. An
//     optional or platform-only dependency counts.
//   - External crates come from Cargo.lock, which does not separate dev- or
//     platform-only edges, so those count too.
//   - Everything under a crate directory counts except its `tests/`,
//     `benches/`, `examples/` and `fuzz/` directories, build output, and `.md`
//     files other than its README. None of those can reach a library build.
//
// `scripts/wasm-inputs.test.mjs` checks the crate closure against
// `cargo metadata`'s own answer whenever cargo is available, so a manifest
// spelling this scan cannot see fails a test instead of going stale.

import { createHash } from "node:crypto";
import { existsSync, readdirSync, readFileSync, realpathSync, statSync } from "node:fs";
import { join, relative, resolve, sep } from "node:path";
import { fileURLToPath } from "node:url";

const here = resolve(fileURLToPath(import.meta.url), "..");
export const REPO_ROOT = resolve(here, "..");

/**
 * Non-crate files that change the output of every wasm build. `Cargo.toml`
 * carries dependency features, lints and profiles; `.cargo/config.toml` the
 * wasm rustflags.
 */
export const SHARED_INPUTS = ["Cargo.toml", "rust-toolchain.toml", ".cargo/config.toml"];

/** Directory names under a crate that are never inputs to its library build. */
const SKIPPED_DIRS = new Set(["tests", "benches", "examples", "fuzz", "target", "node_modules", "pkg"]);

/**
 * The text of a manifest's normal and build dependency tables, headers
 * included (`[dependencies.brink-ir]` names its crate only there), without
 * comments. Dev-dependencies are not part of a `wasm-pack build`, so they
 * are left out unless `dev` asks for them (`scripts/ci-plan.mjs` does: a
 * `cargo test` builds them).
 */
export function dependencyTables(text, { dev = false } = {}) {
  const kept = [];
  let inside = false;
  for (const line of text.split("\n")) {
    const header = line.match(/^\s*\[+([^\]]+)\]+\s*(#.*)?$/);
    if (header) {
      const table = header[1].trim();
      inside =
        /(^|\.)(build-)?dependencies(\.|$)/.test(table) || (dev && /(^|\.)dev-dependencies(\.|$)/.test(table));
    }
    if (inside) kept.push(line.replace(/(^|\s)#.*$/, ""));
  }
  return kept.join("\n");
}

/** Every workspace path crate: name -> repo-relative directory. */
export function workspaceCrates(repoRoot = REPO_ROOT) {
  const crates = new Map();
  for (const parent of ["crates", "crates/internal"]) {
    const dir = join(repoRoot, parent);
    if (!existsSync(dir)) continue;
    for (const entry of readdirSync(dir, { withFileTypes: true })) {
      const manifest = join(dir, entry.name, "Cargo.toml");
      if (!entry.isDirectory() || !existsSync(manifest)) continue;
      const name = readFileSync(manifest, "utf8").match(/^\[package\][^[]*?^name\s*=\s*"([^"]+)"/m)?.[1];
      if (name) crates.set(name, `${parent}/${entry.name}`);
    }
  }
  return crates;
}

/**
 * The names of every workspace crate `crateDir` builds, itself included,
 * sorted.
 */
export function pathCrateClosure(crateDir, repoRoot = REPO_ROOT) {
  const crates = workspaceCrates(repoRoot);
  const root = [...crates].find(([, dir]) => dir === crateDir)?.[0];
  if (!root) throw new Error(`[wasm-inputs] ${crateDir} is not a workspace crate`);

  const seen = new Set();
  const queue = [root];
  while (queue.length > 0) {
    const name = queue.pop();
    if (seen.has(name)) continue;
    seen.add(name);
    const text = dependencyTables(readFileSync(join(repoRoot, crates.get(name), "Cargo.toml"), "utf8"));
    for (const token of text.match(/[A-Za-z0-9_-]+/g) ?? []) {
      if (crates.has(token) && !seen.has(token)) queue.push(token);
    }
  }
  return [...seen].sort();
}

/** Repo-relative directories of every workspace crate `crateDir` builds. */
export function wasmSourceDirs(crateDir, repoRoot = REPO_ROOT) {
  const crates = workspaceCrates(repoRoot);
  return pathCrateClosure(crateDir, repoRoot).map((name) => crates.get(name));
}

/** Parse Cargo.lock's `[[package]]` tables into plain objects. */
export function parseLock(text) {
  return text
    .split(/^\[\[package\]\]$/m)
    .slice(1)
    .map((block) => {
      const field = (key) => block.match(new RegExp(`^${key} = "([^"]*)"$`, "m"))?.[1];
      const deps = block.match(/^dependencies = \[([^\]]*)\]/m)?.[1] ?? "";
      return {
        name: field("name"),
        version: field("version"),
        source: field("source"),
        checksum: field("checksum"),
        dependencies: [...deps.matchAll(/"([^"]+)"/g)].map((m) => m[1]),
      };
    });
}

/**
 * `name version checksum` for every external crate the given workspace crates
 * can reach through Cargo.lock, sorted. Other workspace crates are not walked
 * through: a lock edge to one outside the closure is a dev-dependency.
 */
export function externalCrates(lockText, pathCrates) {
  const packages = parseLock(lockText);
  const inClosure = new Set(pathCrates);
  const out = new Set();
  const seen = new Set();
  const queue = packages.filter((p) => !p.source && inClosure.has(p.name));
  while (queue.length > 0) {
    const pkg = queue.pop();
    const id = `${pkg.name} ${pkg.version} ${pkg.source ?? ""}`;
    if (seen.has(id)) continue;
    seen.add(id);
    if (pkg.source) out.add(`${pkg.name} ${pkg.version} ${pkg.checksum ?? pkg.source}`);
    for (const dep of pkg.dependencies) {
      // An entry is "name", or "name version" when the name is ambiguous.
      const [name, version] = dep.split(" ");
      queue.push(...packages.filter((p) => p.name === name && p.source && (!version || p.version === version)));
    }
  }
  return [...out].sort();
}

/** Repo-relative paths of every file under `dir` that can reach a library build. */
export function sourceFiles(dir, repoRoot = REPO_ROOT) {
  const out = [];
  const walk = (absolute) => {
    for (const entry of readdirSync(absolute, { withFileTypes: true })) {
      const path = join(absolute, entry.name);
      if (entry.isDirectory()) {
        // Only a crate's own top-level `tests/` is cargo's; `src/tests/` is
        // ordinary module source.
        const topLevel = absolute === join(repoRoot, dir);
        const always = entry.name === "target" || entry.name === "node_modules" || entry.name === "pkg";
        if (always || (topLevel && SKIPPED_DIRS.has(entry.name)) || entry.name.startsWith(".")) continue;
        walk(path);
      } else if (!entry.name.endsWith(".md") || entry.name === "README.md") {
        out.push(relative(repoRoot, path).split(sep).join("/"));
      }
    }
  };
  walk(join(repoRoot, dir));
  return out.sort();
}

/** One hash over everything `wasm-pack build <crateDir>` reads. */
export function wasmInputsHash(crateDir, repoRoot = REPO_ROOT) {
  const hash = createHash("sha256");
  const names = pathCrateClosure(crateDir, repoRoot);
  const files = [
    ...SHARED_INPUTS.filter((file) => existsSync(join(repoRoot, file))),
    ...wasmSourceDirs(crateDir, repoRoot).flatMap((dir) => sourceFiles(dir, repoRoot)),
  ];
  for (const file of files) {
    const contents = readFileSync(join(repoRoot, file));
    hash.update(JSON.stringify([file, contents.length]));
    hash.update(contents);
  }
  hash.update(JSON.stringify(externalCrates(readFileSync(join(repoRoot, "Cargo.lock"), "utf8"), names)));
  return hash.digest("hex");
}

/** Newest mtime (ms) of any file `wasm-pack build <crateDir>` compiles. */
export function newestWasmInput(crateDir, repoRoot = REPO_ROOT) {
  const files = [
    ...[...SHARED_INPUTS, "Cargo.lock"].filter((file) => existsSync(join(repoRoot, file))),
    ...wasmSourceDirs(crateDir, repoRoot).flatMap((dir) => sourceFiles(dir, repoRoot)),
  ];
  return Math.max(0, ...files.map((file) => statSync(join(repoRoot, file)).mtimeMs));
}

const invokedDirectly = (() => {
  if (!process.argv[1]) return false;
  try {
    return realpathSync(fileURLToPath(import.meta.url)) === realpathSync(process.argv[1]);
  } catch {
    return false;
  }
})();
if (invokedDirectly) {
  const crateDir = process.argv[2];
  if (!crateDir) {
    console.error("usage: node scripts/wasm-inputs.mjs <crate dir, e.g. crates/brink-web>");
    process.exit(2);
  }
  console.log(wasmInputsHash(crateDir));
}
