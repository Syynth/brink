// Repo-wide guard: the compiler steps that both languages share can't name a
// language.
//
// `.ink` and `.brink` files are lowered to the same HIR. The passes after that
// must not ask which language they are looking at (docs/decision-log.md, "Shared
// compiler passes can't know which language they are looking at"). Rust enforces
// it: a crate can't name a parser, or `Dialect`, unless it depends on the crate
// that defines it. This check keeps those dependencies out.
//
// It reads `[dependencies]` and `[build-dependencies]`, and the same tables
// under `[target.*]`. `[dev-dependencies]` are fine, since tests need a frontend
// to make HIR. It can't see a `bool` that secretly means "native", or a crate
// re-exporting a parser's types; both stay a matter for review.
//
// docs/frontend-split-plan.md is how the code got this way.

import { readFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));

export const REPO_ROOT = resolve(here, "..");

/** The crates that name a language, or sit above the ones that do. */
export const LANGUAGE_CRATES = [
  "brink-syntax",
  "brink-syntax-native",
  "brink-frontend-ink",
  "brink-frontend-native",
  "brink-tools-ink",
  "brink-tools-native",
  "brink-source-info",
  "brink-source-tree",
  "brink-project-config",
  "brink-db",
];

/** The shared steps, as repo-relative crate directories. */
export const SHARED_CRATES = [
  "crates/internal/brink-ir",
  "crates/internal/brink-analyzer",
  "crates/internal/brink-codegen-inkb",
];

/**
 * The names of the crates a manifest depends on outside its tests, looking
 * through `package = "..."` renames.
 */
export function dependencyNames(manifest) {
  const names = [];
  let table = "";
  for (const raw of manifest.split("\n")) {
    const line = raw.trim();
    const header = /^\[([^[\]]+)\]/.exec(line);
    if (header) {
      table = header[1].trim();
      // `[dependencies.brink-syntax]` is a table of its own.
      const own = /(?:^|\.)(?:build-)?dependencies\.([\w-]+)$/.exec(table);
      if (own) names.push(own[1]);
      continue;
    }
    const inOwnTable = /(?:^|\.)(?:build-)?dependencies\.[\w-]+$/.test(table);
    const inList = /(?:^|\.)(?:build-)?dependencies$/.test(table);
    if (!inOwnTable && !inList) continue;
    const renamed = /(?:^|[{,\s])package\s*=\s*"([\w-]+)"/.exec(line);
    if (renamed) names.push(renamed[1]);
    const key = /^([\w-]+)\s*[.=]/.exec(line);
    if (inList && key) names.push(key[1]);
  }
  return names;
}

/** One message for each dependency that breaks the rule. */
export function findLayerViolations(root, crates = SHARED_CRATES) {
  const problems = [];
  for (const crate of crates) {
    const manifest = readFileSync(join(root, crate, "Cargo.toml"), "utf8");
    for (const name of dependencyNames(manifest)) {
      if (LANGUAGE_CRATES.includes(name)) {
        problems.push(
          `${crate}/Cargo.toml depends on ${name}. This step is shared by .ink and .brink, ` +
            `so it can't know the language. Pass what it needs in from brink-db, or record it in the HIR.`,
        );
      }
    }
  }
  return problems;
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const problems = findLayerViolations(REPO_ROOT);
  if (problems.length > 0) {
    for (const problem of problems) console.error(`error: ${problem}`);
    process.exit(1);
  }
  console.log(`ok - ${SHARED_CRATES.length} shared crates don't depend on a language`);
}
