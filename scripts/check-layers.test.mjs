import assert from "node:assert/strict";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";

import { REPO_ROOT, RULES, dependencyNames, findLayerViolations } from "./check-layers.mjs";

test("the repo's shared crates don't depend on a language", () => {
  assert.deepEqual(findLayerViolations(REPO_ROOT), []);
});

test("every way to write a dependency is seen", () => {
  const manifest = `
[package]
name = "x"

[dependencies]
a = { workspace = true }
b.workspace = true
c = "1"
renamed = { package = "d", version = "1" }
# commented = "1"

[dependencies.e]
version = "1"

[build-dependencies]
f = "1"

[target.'cfg(unix)'.dependencies]
g = "1"

[lints]
workspace = true
`;
  assert.deepEqual(dependencyNames(manifest), ["a", "b", "c", "d", "renamed", "e", "f", "g"]);
});

/** What the rules say about a repo where each shared crate has this manifest. */
function violationsWith(manifest) {
  const root = mkdtempSync(join(tmpdir(), "check-layers-"));
  try {
    for (const crate of RULES.flatMap((rule) => rule.crates)) {
      mkdirSync(join(root, crate), { recursive: true });
      writeFileSync(join(root, crate, "Cargo.toml"), manifest);
    }
    return findLayerViolations(root).map((problem) => problem.split(". ")[0]);
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
}

test("a parser is reported as a dependency but not as a dev-dependency", () => {
  const manifest = (table) => `[${table}]\nbrink-syntax = { workspace = true }\n`;
  assert.deepEqual(violationsWith(manifest("dev-dependencies")), []);
  assert.deepEqual(violationsWith(manifest("dependencies")), [
    "crates/internal/brink-ir/Cargo.toml depends on brink-syntax",
    "crates/internal/brink-analyzer/Cargo.toml depends on brink-syntax",
    "crates/internal/brink-codegen-inkb/Cargo.toml depends on brink-syntax",
    "crates/internal/brink-codegen-json/Cargo.toml depends on brink-syntax",
    "crates/internal/brink-ide/Cargo.toml depends on brink-syntax",
  ]);
});

test("the editor tools can pick a language", () => {
  const problems = violationsWith("[dependencies]\nbrink-db = { workspace = true }\n");
  assert.equal(problems.length, 4);
  assert.ok(!problems.some((problem) => problem.includes("brink-ide")));
});
