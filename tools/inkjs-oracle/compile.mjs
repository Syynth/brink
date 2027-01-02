// Compile stories with inkjs and write `inkjs.json` next to each one.
//
//   node compile.mjs <story.ink>...
//
// Makes the expected output for `tests/integration/ink_layout.rs` in
// brink-test-harness.
import { readFileSync, writeFileSync } from "node:fs";
import { basename, dirname, join } from "node:path";
import { compileStory } from "./explorer.mjs";

for (const path of process.argv.slice(2)) {
  const dir = dirname(path);
  const json = JSON.parse(compileStory(readFileSync(path, "utf8"), dir, basename(path)).ToJson());
  writeFileSync(join(dir, "inkjs.json"), `${JSON.stringify(json)}\n`);
}
