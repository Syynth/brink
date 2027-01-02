import { expect, it, vi } from "vitest";

// What the JSON holds is covered by `crates/brink-web/src/compile.rs`. This is
// about the wrapper passing the files on and reading the answer.
const raw = vi.hoisted(() => ({
  compile_ink_json: vi.fn((_entry: string, _files: string) =>
    JSON.stringify({ ok: true, ink_json: "{}", warnings: [] }),
  ),
}));

vi.mock("brink-web", () => ({ default: async () => undefined, ...raw }));

import { compileInkJson } from "../index";

it("compileInkJson passes the project on and returns the result", () => {
  const files = { "main.ink": "INCLUDE b.ink\n", "b.ink": "Hi.\n" };
  const result = compileInkJson("main.ink", files);
  expect(result).toEqual({ ok: true, ink_json: "{}", warnings: [] });
  const [entry, sent] = raw.compile_ink_json.mock.calls[0];
  expect(entry).toBe("main.ink");
  expect(JSON.parse(sent)).toEqual(files);
});
