// Repo-wide guard: the code that both languages share can't name a language.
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
// `brink-ide`, which decides what the editor tools do, has to know which language
// a file is in, to pick its tools crate. But it can't have a parser or a frontend:
// what it needs from a file's text goes through
// `brink_ir::source_tools::SourceTools`.
//
// It also keeps one way to open a project and compile it. Every program does that
// through `LiveProject` (or `brink_compiler`, which uses it), so that a fix counts
// for all of them. So only `brink-db` may depend on the code generator, and outside
// the tests nothing else may make a `ProjectDb`. That part is a search of the text:
// it skips `#[cfg(test)]` modules at the end of a file and files of tests, and it
// can't see a `ProjectDb` made by a macro or under another name.
//
// docs/frontend-split-plan.md, docs/editor-tools-plan.md and
// docs/live-project-plan.md are how the code got this way.

import { readFileSync, readdirSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));

export const REPO_ROOT = resolve(here, "..");

/** The crates that read one language's text. */
export const PARSER_CRATES = [
  "brink-syntax",
  "brink-syntax-native",
  "brink-frontend-ink",
  "brink-frontend-native",
];

/** The crates that name a language, or sit above the ones that do. */
export const LANGUAGE_CRATES = [
  ...PARSER_CRATES,
  "brink-tools-ink",
  "brink-tools-native",
  "brink-source-info",
  "brink-source-tree",
  "brink-project-config",
  "brink-environment",
  "brink-db",
];

/** What each crate that both languages share can't depend on, by its directory. */
export const RULES = [
  {
    crates: [
      "crates/internal/brink-ir",
      "crates/internal/brink-analyzer",
      "crates/internal/brink-codegen-inkb",
      "crates/internal/brink-codegen-json",
    ],
    forbidden: LANGUAGE_CRATES,
    instead:
      "This step is shared by .ink and .brink, so it can't know the language. " +
      "Pass what it needs in from brink-db, or record it in the HIR.",
  },
  {
    crates: ["crates/internal/brink-ide"],
    forbidden: PARSER_CRATES,
    instead:
      "The editor tools are shared by .ink and .brink, so they can't read either one's text. " +
      "Use the HIR, or add what is missing to brink_ir::source_tools::SourceTools.",
  },
];

/** The crates that may depend on the code generator. */
export const MAY_GENERATE_CODE = {
  "crates/internal/brink-db": "compiles the open project",
  "crates/brink-compiler": "names the generator's error in its own",
};

/** Where a `ProjectDb` may be made outside the tests. */
export const MAY_MAKE_A_PROJECT_DB = {
  "crates/internal/brink-db/": "LiveProject is made of one",
  "crates/internal/brink-test-harness/": "only for tests and benchmarks",
  "crates/internal/brink-ide/": "is given one; its tests make them",
  "crates/brink-web/src/classifier.rs": "colours the text of one file, which needs no project",
};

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

/** One message for each dependency that breaks a rule. */
export function findLayerViolations(root, rules = RULES) {
  const problems = [];
  for (const { crates, forbidden, instead } of rules) {
    for (const crate of crates) {
      const manifest = readFileSync(join(root, crate, "Cargo.toml"), "utf8");
      for (const name of dependencyNames(manifest)) {
        if (forbidden.includes(name)) {
          problems.push(`${crate}/Cargo.toml depends on ${name}. ${instead}`);
        }
      }
    }
  }
  return problems;
}

const SKIPPED_FOLDERS = new Set(["target", "node_modules", "pkg"]);

/** Every file under `dir` that `wanted` picks, as sorted paths from `root`. */
function filesUnder(root, dir, wanted) {
  const entries = readdirSync(join(root, dir), { withFileTypes: true });
  return entries
    .sort((a, b) => (a.name < b.name ? -1 : 1))
    .flatMap((entry) => {
      const path = dir ? `${dir}/${entry.name}` : entry.name;
      if (!entry.isDirectory()) return wanted(path) ? [path] : [];
      const skip = entry.name.startsWith(".") || SKIPPED_FOLDERS.has(entry.name);
      return skip ? [] : filesUnder(root, path, wanted);
    });
}

/** The code of a Rust file without its comments and the tests at its end. */
export function shippedCode(source) {
  const [code] = source.split(/^#\[cfg\(test\)\]\n(?:#\[.*\]\n)*(?:pub(?:\(.*\))? )?mod \w+ \{/m);
  return code.replace(/\/\/.*$/gm, "");
}

/** One message for each place outside `brink-db` that compiles in its own way. */
export function findOtherRoutes(root) {
  const problems = [];
  const isSource = (path) => /\/src\/.*\.rs$/.test(path) && !/\/tests?(\.rs$|\/)/.test(path);
  for (const path of filesUnder(root, "", (p) => p.endsWith("/Cargo.toml") || isSource(p))) {
    const text = readFileSync(join(root, path), "utf8");
    if (path.endsWith("/Cargo.toml")) {
      const crate = dirname(path);
      const generates = dependencyNames(text).includes("brink-codegen-inkb");
      if (generates && !(crate in MAY_GENERATE_CODE)) {
        problems.push(
          `${path} depends on brink-codegen-inkb. ` +
            "Compile with brink_compiler, so there is one way to do it.",
        );
      }
      continue;
    }
    const allowed = Object.keys(MAY_MAKE_A_PROJECT_DB).some((prefix) => path.startsWith(prefix));
    if (!allowed && /\bProjectDb::(new|default)\b/.test(shippedCode(text))) {
      problems.push(
        `${path} makes a ProjectDb. ` +
          "Open the project with brink_db::LiveProject or brink_compiler::project::open.",
      );
    }
  }
  return problems;
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const problems = [...findLayerViolations(REPO_ROOT), ...findOtherRoutes(REPO_ROOT)];
  if (problems.length > 0) {
    for (const problem of problems) console.error(`error: ${problem}`);
    process.exit(1);
  }
  const count = RULES.flatMap((rule) => rule.crates).length;
  console.log(`ok - ${count} shared crates don't depend on a language's text`);
  console.log("ok - there is one way to open a project and compile it");
}
