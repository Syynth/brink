/**
 * A story that includes a file from outside its folder: a real project session
 * and compiler over the real provider, with the shell's commands played by a
 * few lines here. What the shell allows is tested in `src-tauri/src/outside.rs`.
 */
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import { ProjectSession } from "@brink-lang/editor";
import { initRealWasmOnce } from "./init-real-wasm.js";

const invoke = vi.fn();
vi.mock("@tauri-apps/api/core", () => ({ invoke: (...args: unknown[]) => invoke(...args) }));
vi.mock("@tauri-apps/api/event", () => ({ listen: () => Promise.resolve(() => {}) }));

const { TauriFileProvider } = await import("../tauri-provider.js");

const SHARED = "/books/shared";
const INSIDE = { "main.ink": "INCLUDE ../shared/inn.ink\n-> inn\n" };
const OUTSIDE: Record<string, string> = {
  "../shared/inn.ink": "INCLUDE ../shared/bar.ink\n== inn ==\nAn inn.\n-> bar\n",
  "../shared/bar.ink": "== bar ==\nA bar.\n-> END\n",
};

let answer: boolean | null;
let project: ProjectSession;
let provider: InstanceType<typeof TauriFileProvider>;
let asked: string[][];
let stale: number;

function shell(command: string, args: Record<string, unknown> = {}): unknown {
  switch (command) {
    case "list_files":
      return Object.keys(INSIDE);
    case "read_file": {
      const text = (INSIDE as Record<string, string>)[args.rel as string];
      if (text === undefined) throw new Error("not in the project");
      return text;
    }
    case "read_outside_file": {
      const text = OUTSIDE[args.path as string];
      if (text === undefined) return { kind: "missing" };
      if (answer === null) return { kind: "ask", folder: SHARED };
      return answer ? { kind: "text", text } : { kind: "refused", folder: SHARED };
    }
    case "answer_outside_folder":
      answer = args.allowed as boolean;
      return undefined;
    case "outside_folders":
      return answer === null ? [] : [{ folder: SHARED, allowed: answer }];
    default:
      return undefined;
  }
}

const problems = (): string => {
  const result = project.getSession().compileProject("main.ink");
  return [result.error ?? "", ...(result.warnings ?? []).map((w) => w.message)].join("\n");
};
const outsideFiles = (): string[] =>
  Object.keys(project.getFiles()).filter((path) => path.startsWith("../"));

beforeAll(() => initRealWasmOnce());

beforeEach(async () => {
  answer = null;
  asked = [];
  stale = 0;
  invoke.mockImplementation(async (command: string, args?: Record<string, unknown>) =>
    shell(command, args),
  );
  provider = new TauriFileProvider("/books/story");
  provider.onAsk = (folders) => asked.push(folders);
  project = new ProjectSession({
    provider,
    entryFile: "main.ink",
    onIncludesResolved: () => (stale += 1),
  });
  await project.initialize();
});

afterEach(() => project.destroy());

describe("a story that includes a file from outside its folder", () => {
  it("asks once, and the error says how to allow it", async () => {
    await project.refreshIncludes();
    expect(asked).toEqual([[SHARED]]);
    expect(outsideFiles()).toEqual([]);
    expect(problems()).toContain("You can allow it in Settings › Outside folders");
    expect(await provider.outsideFolders()).toEqual([{ folder: SHARED, allowed: null }]);
  });

  it("gets the file, and what that includes, when the author allows it", async () => {
    await provider.answerOutsideFolder(SHARED, true);
    await vi.waitFor(() => expect(outsideFiles()).toHaveLength(2));
    expect(problems()).toBe("");
    expect(stale).toBe(1); // for the file that the included one includes
    expect(asked.at(-1)).toEqual([]);
    expect(project.isReadOnly("../shared/inn.ink")).toBe(true);
    expect(project.dirtyPaths()).toEqual([]);
  });

  it("loses them when the author takes that back", async () => {
    await provider.answerOutsideFolder(SHARED, true);
    await vi.waitFor(() => expect(outsideFiles()).toHaveLength(2));
    await provider.answerOutsideFolder(SHARED, false);
    await vi.waitFor(() => expect(problems()).toContain("Settings › Outside folders"));
    expect(outsideFiles()).toEqual([]);
    expect(await provider.outsideFolders()).toEqual([{ folder: SHARED, allowed: false }]);
  });

  it("is told about a file that doesn't exist, without being asked", async () => {
    project.applyEdit("main.ink", "INCLUDE ../shared/typo.ink\nHi.\n");
    await project.refreshIncludes();
    expect(problems()).toContain("there is no file `../shared/typo.ink`");
    expect(asked.at(-1)).toEqual([]);
  });

  it("works like before with a shell that can't do this", async () => {
    invoke.mockImplementation(async (command: string, args?: Record<string, unknown>) => {
      if (command === "read_outside_file") throw new Error("no such command");
      return shell(command, args);
    });
    const old = new TauriFileProvider("/books/story");
    expect(await old.requestFile("../shared/inn.ink")).toBeNull();
    expect(old.whyUnavailable("../shared/inn.ink")).toBeUndefined();
  });
});
