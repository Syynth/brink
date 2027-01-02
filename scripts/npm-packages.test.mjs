// npm rejects a publish from our release workflow if the package doesn't name
// this repository, because the workflow publishes with provenance.

import assert from "node:assert/strict";
import { existsSync, readdirSync, readFileSync } from "node:fs";
import { it } from "node:test";

const root = new URL("../packages/", import.meta.url);

it("every package we publish to npm names this repository", () => {
  const published = readdirSync(root)
    .filter((dir) => existsSync(new URL(`${dir}/package.json`, root)))
    .map((dir) => [dir, JSON.parse(readFileSync(new URL(`${dir}/package.json`, root), "utf8"))])
    .filter(([, pkg]) => !pkg.private);
  assert.ok(published.length >= 4, "found the published packages");
  for (const [dir, { name, repository }] of published) {
    const expected = {
      type: "git",
      url: "git+https://github.com/Syynth/brink.git",
      directory: `packages/${dir}`,
    };
    assert.deepEqual(repository, expected, name);
  }
});
