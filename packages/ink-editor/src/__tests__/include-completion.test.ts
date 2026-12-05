/**
 * `INCLUDE` path completion (#3731, decision log 2026-12-04, "INCLUDE path
 * completion lives in brink-ide and offers files not yet included").
 *
 * The session decides which files an `INCLUDE` line offers. What this
 * source must get right is when to ask and what to replace:
 *
 * - it asks on an `INCLUDE` line even where no word is being typed (right
 *   after the keyword's space, or after a `/`), which the word rule alone
 *   would skip;
 * - it replaces from `replace_from`, the start of the path, not from the
 *   start of the word at the caret, which a `/` would cut short.
 */
import { describe, it, expect } from "vitest";
import { EditorState } from "@codemirror/state";
import { CompletionContext, type CompletionResult } from "@codemirror/autocomplete";
import type { CompletionItem } from "@brink/wasm-types";
import { brinkCompletionSource } from "../completions.js";

function ask(doc: string, items: CompletionItem[]): { asked: number; result: CompletionResult | null } {
  let asked = 0;
  const source = brinkCompletionSource({
    getCompletions: () => {
      asked += 1;
      return items;
    },
  });
  const state = EditorState.create({ doc });
  const result = source(new CompletionContext(state, doc.length, false));
  if (result instanceof Promise) throw new Error("the stub answers synchronously");
  return { asked, result };
}

const file = (name: string, replace_from: number): CompletionItem => ({
  name,
  kind: "file",
  replace_from,
});

describe("INCLUDE path completion (#3731)", () => {
  it("asks right after the keyword's space, where no word is typed", () => {
    const doc = "INCLUDE ";
    const { asked, result } = ask(doc, [file("other.ink", 8)]);
    expect(asked).toBe(1);
    expect(result?.from).toBe(8);
  });

  it("replaces the whole path from replace_from, past the `/`", () => {
    const doc = "INCLUDE parts/a.ink\nINCLUDE parts/";
    const pathStart = doc.lastIndexOf("parts/");
    const { asked, result } = ask(doc, [file("parts/b.ink", pathStart)]);
    expect(asked).toBe(1);
    expect(result?.from).toBe(pathStart);
    expect(result?.options.map((o) => o.label)).toEqual(["parts/b.ink"]);
  });

  it("still asks nothing on a line with no word and no INCLUDE", () => {
    const { asked, result } = ask("Some prose and ", []);
    expect(asked).toBe(0);
    expect(result).toBeNull();
  });

  it("keeps the word's start for ordinary completions", () => {
    const doc = "-> sta";
    const { result } = ask(doc, [{ name: "start", kind: "knot" }]);
    expect(result?.from).toBe(3);
  });
});
