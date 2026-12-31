import assert from "node:assert/strict";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";

import { REPO_ROOT, dependencyNames, findLayerViolations } from "./check-layers.mjs";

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

test("a parser is reported as a dependency but not as a dev-dependency", () => {
  const root = mkdtempSync(join(tmpdir(), "check-layers-"));
  try {
    const write = (manifest) => writeFileSync(join(root, "shared", "Cargo.toml"), manifest);
    mkdirSync(join(root, "shared"));

    write("[dev-dependencies]\nbrink-syntax = { workspace = true }\n");
    assert.deepEqual(findLayerViolations(root, ["shared"]), []);

    write("[dependencies]\nbrink-syntax = { workspace = true }\n");
    const [problem, ...rest] = findLayerViolations(root, ["shared"]);
    assert.match(problem, /shared\/Cargo\.toml depends on brink-syntax\./);
    assert.deepEqual(rest, []);
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
});
