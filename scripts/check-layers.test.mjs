import assert from "node:assert/strict";
import { existsSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { test } from "node:test";

import {
  MAY_GENERATE_CODE,
  MAY_MAKE_A_PROJECT_DB,
  REPO_ROOT,
  RULES,
  dependencyNames,
  findLayerViolations,
  findOtherRoutes,
} from "./check-layers.mjs";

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

/** What a check finds in a repo of these files, without the advice. */
function problemsIn(files, check) {
  const root = mkdtempSync(join(tmpdir(), "check-layers-"));
  try {
    for (const [path, text] of Object.entries(files)) {
      mkdirSync(dirname(join(root, path)), { recursive: true });
      writeFileSync(join(root, path), text);
    }
    return check(root).map((problem) => problem.split(". ")[0]);
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
}

/** What the rules say about a repo where each shared crate has this manifest. */
function violationsWith(manifest) {
  const crates = RULES.flatMap((rule) => rule.crates);
  const files = crates.map((crate) => [`${crate}/Cargo.toml`, manifest]);
  return problemsIn(Object.fromEntries(files), findLayerViolations);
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

test("the repo has one way to open a project and compile it", () => {
  assert.deepEqual(findOtherRoutes(REPO_ROOT), []);
  for (const path of Object.keys({ ...MAY_GENERATE_CODE, ...MAY_MAKE_A_PROJECT_DB })) {
    assert.ok(existsSync(join(REPO_ROOT, path)), `${path} is gone, so its exception can go too`);
  }
});

test("another way to compile is reported, but not in tests", () => {
  const makesOne = "fn open() {\n    let db = ProjectDb::new();\n}\n";
  const generates = (table) => `[${table}]\nbrink-codegen-inkb = { workspace = true }\n`;
  const files = {
    "crates/new/Cargo.toml": generates("dependencies"),
    "crates/new/src/lib.rs": makesOne,
    "packages/app/src-tauri/src/lib.rs": makesOne.replace("new", "default"),
    "crates/fine/Cargo.toml": generates("dev-dependencies"),
    "crates/fine/src/lib.rs": `// ProjectDb::new()\n#[cfg(test)]\nmod tests {\n${makesOne}}\n`,
    "crates/fine/src/batch/tests.rs": makesOne,
    "crates/fine/tests/integration/main.rs": makesOne,
    "crates/fine/target/src/lib.rs": makesOne,
    "crates/internal/brink-db/src/live.rs": makesOne,
  };
  assert.deepEqual(problemsIn(files, findOtherRoutes), [
    "crates/new/Cargo.toml depends on brink-codegen-inkb",
    "crates/new/src/lib.rs makes a ProjectDb",
    "packages/app/src-tauri/src/lib.rs makes a ProjectDb",
  ]);
});
