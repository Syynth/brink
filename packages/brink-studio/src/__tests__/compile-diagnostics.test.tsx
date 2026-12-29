/**
 * What the studio does with the compiler's diagnostics, from a compile to the
 * squiggles in the open editor (#3278). The compiler itself is a stand-in:
 * `setMockCompile` in the brink-web mock.
 */
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, createElement } from "react";
import { createRoot } from "react-dom/client";
import { forEachDiagnostic } from "@codemirror/lint";
import { EditorView } from "@codemirror/view";
import { DocumentSessions, InMemoryFileProvider, ProjectSession } from "@brink-lang/editor";
import { initWasm } from "@brink-lang/web";
import { createStudioStore } from "@brink/studio-store";
import { ProblemsContextMenu, StoreProvider } from "@brink/studio-ui";
import type { CompileResult, Diagnostic } from "@brink/wasm-types";
import { setMockCompile } from "../__mocks__/brink-web";

(globalThis as Record<string, unknown>).IS_REACT_ACT_ENVIRONMENT = true;

const MAIN = "=== intro ===\nVAR roll = 0\n";
const SHADOWS: Diagnostic = {
  file: "main.ink",
  start: MAIN.indexOf("VAR roll"),
  end: MAIN.indexOf("VAR roll") + 3,
  message: "name shadows a built-in function: `roll`",
  severity: "Warning",
  code: "E035",
};

/** Reports {@link SHADOWS} the way the compiler does: until it is suppressed
 *  or no longer true. */
const reportsShadowing = (files: ReadonlyMap<string, string>) => {
  const main = files.get("main.ink") ?? "";
  const start = main.indexOf("VAR roll");
  const silent =
    start < 0 ||
    main.includes("brink-disable") ||
    (files.get("brink.toml") ?? "").includes('E035 = "allow"');
  return { warnings: silent ? [] : [{ ...SHADOWS, start, end: start + 3 }] };
};

describe("compiler diagnostics in the studio", () => {
  const cleanups: (() => void)[] = [];

  beforeEach(() => {
    vi.useFakeTimers();
  });

  afterEach(() => {
    setMockCompile(null);
    for (const cleanup of cleanups.splice(0).reverse()) cleanup();
    vi.useRealTimers();
  });

  const settle = () => act(() => vi.advanceTimersByTimeAsync(2000));

  async function open() {
    await initWasm();
    const project = new ProjectSession({
      provider: new InMemoryFileProvider({
        "main.ink": MAIN,
        "side.ink": MAIN,
        "brink.toml": '[project]\nentry = "main.ink"\n',
      }),
      entryFile: "main.ink",
    });
    await project.initialize();
    const results: CompileResult[] = [];
    const documents = new DocumentSessions(project, {
      onCompileResult: (result) => results.push(result),
    });
    cleanups.push(() => documents.dispose());
    const mount = (path: string): EditorView => {
      const parent = document.createElement("div");
      document.body.appendChild(parent);
      const dispose = documents.mountView(path, path, parent);
      cleanups.push(() => {
        dispose();
        parent.remove();
      });
      const dom = parent.querySelector<HTMLElement>(".cm-editor");
      const view = dom === null ? null : EditorView.findFromDOM(dom);
      if (view === null) throw new Error("no editor mounted");
      return view;
    };
    return { project, documents, results, mount };
  }

  function squiggles(view: EditorView): string[] {
    const found: string[] = [];
    forEachDiagnostic(view.state, (d, from, to) => {
      found.push(`${d.source ?? d.severity}: ${view.state.sliceDoc(from, to)}`);
    });
    return found;
  }

  it("underlines a warning in its own file only, until the text is fixed", async () => {
    setMockCompile(reportsShadowing);
    const studio = await open();
    const main = studio.mount("main.ink");
    const side = studio.mount("side.ink");
    await settle();
    expect(squiggles(main)).toEqual(["E035: VAR"]);
    expect(squiggles(side)).toEqual([]);

    const at = MAIN.indexOf("roll");
    main.dispatch({ changes: { from: at, to: at + 4, insert: "dice" } });
    await settle();
    expect(squiggles(main)).toEqual([]);
  });

  it("shows why a story doesn't compile", async () => {
    setMockCompile(() => ({ error: "no way in" }));
    const studio = await open();
    const main = studio.mount("main.ink");
    await settle();
    expect(studio.results.at(-1)).toMatchObject({ ok: false, error: "no way in" });
    const messages: string[] = [];
    forEachDiagnostic(main.state, (d) => messages.push(d.message));
    expect(messages).toEqual(["no way in"]);
  });

  // The last one changes only `brink.toml`, so nothing happens in the view
  // that shows the squiggle: it once stayed (#3260).
  it.each(["on this line", "in this file", "in this project"])(
    "clears the underline when the warning is suppressed %s",
    async (scope) => {
      setMockCompile(reportsShadowing);
      const studio = await open();
      const main = studio.mount("main.ink");
      await settle();
      expect(squiggles(main)).toEqual(["E035: VAR"]);

      const store = createStudioStore();
      store.setState({
        _project: studio.project as never,
        _documents: studio.documents as never,
        outline: [{ path: "brink.toml", symbols: [], mounted: false }],
      });
      const menu = document.createElement("div");
      document.body.appendChild(menu);
      const root = createRoot(menu);
      cleanups.push(() => {
        act(() => root.unmount());
        menu.remove();
      });
      act(() => {
        root.render(
          createElement(StoreProvider, {
            store,
            children: createElement(ProblemsContextMenu, {
              target: { x: 0, y: 0, diagnostic: SHADOWS },
              onClose: () => {},
            }),
          }),
        );
      });
      const item = [...menu.querySelectorAll<HTMLElement>(".brink-context-menu-item")].find(
        (element) => element.textContent === `Suppress E035 ${scope}`,
      );
      expect(item).toBeDefined();
      act(() => item?.click());
      await settle();
      expect(squiggles(main)).toEqual([]);
    },
  );
});
