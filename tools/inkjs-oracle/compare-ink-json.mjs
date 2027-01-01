// Compare brink's ink JSON with inkjs's, over every `story.ink` in a folder.
//
//   cargo run --release -p brink-test-harness --bin emit_ink_json -- <stories> <out>
//   node compare-ink-json.mjs <stories> <out>        (after `npm ci` here)
//
// A story has the same structure when the two JSON trees are equal, paths
// included. It plays the same when inkjs gets the same text, tags, choices and
// variables from both, in up to 40 playthroughs 6 choices deep. Object key
// order doesn't count.

import { fork } from "node:child_process";
import { existsSync, readFileSync, readdirSync } from "node:fs";
import { createRequire } from "node:module";
import { availableParallelism } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { isDeepStrictEqual } from "node:util";
import { Explorer, compileStory } from "./explorer.mjs";

const { Story } = createRequire(import.meta.url)("inkjs/engine/Story");

const LIMITS = { maxEpisodes: 40, maxDepth: 6, maxStepsPerEpisode: 2000 };
const STORY_TIMEOUT_MS = 20_000;

/** Every folder under `root` that has a `story.ink`, relative to `root`. */
function findStories(root, dir = "") {
  const entries = readdirSync(join(root, dir), { withFileTypes: true });
  const here = entries.some((e) => e.name === "story.ink") ? [dir] : [];
  const below = entries.filter((e) => e.isDirectory());
  return [...here, ...below.flatMap((e) => findStories(root, join(dir, e.name)))].sort();
}

/** What a player sees, and the variables. */
function play(json) {
  const story = new Story(json);
  story.allowExternalFunctionFallbacks = true;
  return new Explorer(story, LIMITS).explore().map((episode) => ({
    path: episode.choice_path,
    // The message of an error names an address, which is compared on its own.
    outcome: episode.outcome.Error ? "Error" : episode.outcome,
    steps: episode.steps.map((s) => [s.text, s.tags, s.outcome, s.variable_changes]),
  }));
}

/** The first place two JSON trees differ. */
function firstDifference(a, b, path = "") {
  if (isDeepStrictEqual(a, b)) return null;
  const isTree = (x) => x !== null && typeof x === "object";
  if (isTree(a) && isTree(b) && Array.isArray(a) === Array.isArray(b)) {
    for (const key of new Set([...Object.keys(a), ...Object.keys(b)])) {
      const found = firstDifference(a[key], b[key], `${path}/${key}`);
      if (found) return found;
    }
  }
  const show = (x) => (JSON.stringify(x) ?? "nothing").slice(0, 80);
  return `${path}: inkjs ${show(a)}, brink ${show(b)}`;
}

function compare(root, out, story) {
  const dir = join(root, story);
  const source = readFileSync(join(dir, "story.ink"), "utf8").replace(/^\uFEFF/, "");
  let theirs;
  let expected;
  try {
    theirs = compileStory(source, dir, "story.ink").ToJson();
    expected = play(theirs);
  } catch {
    return { result: "not a story inkjs can play" };
  }
  const file = join(out, story, "out.json");
  if (!existsSync(file)) return { result: "no JSON from brink" };
  const ours = readFileSync(file, "utf8");
  const layout = firstDifference(JSON.parse(theirs), JSON.parse(ours));
  let actual;
  try {
    actual = play(ours);
  } catch (error) {
    return { result: "plays differently", layout, detail: String(error.message) };
  }
  const detail = firstDifference(expected, actual);
  return { result: detail ? "plays differently" : "plays the same", layout, detail };
}

async function main(root, out) {
  const todo = findStories(root);
  const results = [];
  const worker = async () => {
    let child;
    while (todo.length > 0) {
      const story = todo.shift();
      child ??= fork(fileURLToPath(import.meta.url), ["--worker", root, out]);
      const running = child;
      const result = await new Promise((resolve) => {
        const timer = setTimeout(() => resolve(null), STORY_TIMEOUT_MS);
        running.removeAllListeners();
        running.once("message", (m) => (clearTimeout(timer), resolve(m)));
        running.once("exit", () => (clearTimeout(timer), resolve(null)));
        running.send(story);
      });
      results.push({ story, ...(result ?? { result: "timed out" }) });
      if (!result) {
        child.kill();
        child = undefined;
      }
    }
    child?.kill();
  };
  await Promise.all(Array.from({ length: availableParallelism() }, worker));

  const counts = {};
  for (const r of results.sort((a, b) => (a.story < b.story ? -1 : 1))) {
    counts[r.result] = (counts[r.result] ?? 0) + 1;
    if (r.detail) console.log(`${r.story}: plays differently at ${r.detail}`);
    else if (r.layout) console.log(`${r.story}: different structure at ${r.layout}`);
  }
  const compared = results.filter((r) => r.layout !== undefined);
  console.log(counts);
  console.log(`same structure: ${compared.filter((r) => !r.layout).length} of ${compared.length}`);
}

const args = process.argv.slice(2);
if (args[0] === "--worker") {
  process.on("message", (story) => process.send(compare(args[1], args[2], story)));
} else if (args.length === 2) {
  await main(...args);
} else {
  console.error("usage: node compare-ink-json.mjs <stories> <emit_ink_json output>");
  process.exitCode = 2;
}
