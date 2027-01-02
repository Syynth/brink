import { describe, expect, it, vi } from "vitest";
import { defaultExportName, exportStoryToInkb, type ExportApi } from "../export.js";

/** An `ExportApi` stub modelling the ASYNC compile landing (worker road,
 * W4): `dispatch("compile.run")` swaps the diagnostics object identity a
 * microtask later — exactly how `landCompileResult` replaces it in the
 * real store — which is the signal `exportStoryToInkb` awaits before
 * reading the bytes. */
function stubApi(
  storyBytes: Uint8Array | null,
  diagnostics = { errors: 0, warnings: 0 },
  projectDialect: unknown = null,
  files: { unsaved?: string[]; inConflict?: string[]; cannotSave?: boolean } = {},
): {
  api: ExportApi;
  notify: ReturnType<typeof vi.fn>;
  dispatch: ReturnType<typeof vi.fn>;
} {
  const notify = vi.fn();
  let current = { ...diagnostics };
  let unsaved = files.unsaved ?? [];
  const dispatch = vi.fn((command: string) => {
    if (command === "file.saveAll") {
      if (files.cannotSave !== true) unsaved = [];
      return true;
    }
    queueMicrotask(() => {
      current = { ...current };
    });
    return true;
  });
  const api: ExportApi = {
    dispatch,
    getStoryBytes: () => storyBytes,
    select: (sel) => sel({ diagnostics: current, projectDialect } as never),
    notify,
    getDirtyFiles: () => unsaved,
    getConflictedFiles: () => files.inConflict ?? [],
  };
  return { api, notify, dispatch };
}

/** For an export that has nothing to save, and so mustn't ask. */
const nothingToSave = (): Promise<boolean> => {
  throw new Error("asked to save, with nothing to save");
};

describe("defaultExportName", () => {
  it("derives <project-folder>.inkb from the root path", () => {
    expect(defaultExportName("/Users/ben/projects/my-story")).toBe("my-story.inkb");
  });

  it("falls back to the whole root when there is no path separator", () => {
    expect(defaultExportName("my-story")).toBe("my-story.inkb");
  });
});

describe("exportStoryToInkb", () => {
  it("writes the resolved dialect beside the story only when the project declares one (#3393)", async () => {
    const bytes = new Uint8Array([1, 2, 3]);
    const dialect = { version: 1, name: "at-cue", elements: [] };
    const { api } = stubApi(bytes, undefined, dialect);
    const saveDialog = vi.fn<(name: string, bytes: Uint8Array) => Promise<string | null>>(
      async () => "/tmp/x",
    );
    await exportStoryToInkb(api, "/p/my-story", saveDialog, nothingToSave);
    expect(saveDialog).toHaveBeenCalledTimes(2);
    expect(saveDialog.mock.calls[1][0]).toBe("my-story.dialect.json");
    expect(JSON.parse(new TextDecoder().decode(saveDialog.mock.calls[1][1]))).toEqual(dialect);

    const none = stubApi(bytes);
    const onlyStory = vi.fn(async () => "/tmp/x");
    await exportStoryToInkb(none.api, "/p/my-story", onlyStory, nothingToSave);
    expect(onlyStory).toHaveBeenCalledTimes(1);
  });

  it("compiles via compile.run, then hands the bytes to the save dialog", async () => {
    const bytes = new Uint8Array([1, 2, 3]);
    const { api, dispatch, notify } = stubApi(bytes);
    const saveDialog = vi.fn(async () => "/tmp/my-story.inkb");

    await exportStoryToInkb(api, "/projects/my-story", saveDialog, nothingToSave);

    expect(dispatch).toHaveBeenCalledWith("compile.run");
    expect(saveDialog).toHaveBeenCalledWith("my-story.inkb", bytes);
    expect(notify).not.toHaveBeenCalled();
  });

  it("notifies an error and never opens the dialog when the compile failed", async () => {
    // Regression guard: revert the `bytes === null` early-return in
    // export.ts and this test goes red — saveDialog gets called with an
    // empty/undefined artifact instead of being skipped.
    const { api, notify } = stubApi(null, { errors: 2, warnings: 1 });
    const saveDialog = vi.fn(async () => "/tmp/x.inkb");

    await exportStoryToInkb(api, "/projects/my-story", saveDialog, nothingToSave);

    expect(saveDialog).not.toHaveBeenCalled();
    expect(notify).toHaveBeenCalledWith(
      expect.objectContaining({ severity: "error", source: "export" }),
    );
    expect(notify.mock.calls[0]?.[0].message).toContain("2 compile error(s)");
  });

  it("notifies an error when the save dialog itself rejects", async () => {
    const bytes = new Uint8Array([9]);
    const { api, notify } = stubApi(bytes);
    const saveDialog = vi.fn(async () => {
      throw new Error("disk full");
    });

    await exportStoryToInkb(api, "/projects/my-story", saveDialog, nothingToSave);

    expect(notify).toHaveBeenCalledWith(
      expect.objectContaining({ severity: "error", source: "export" }),
    );
    expect(notify.mock.calls[0]?.[0].message).toContain("disk full");
  });

  it("does not throw when the user cancels the dialog (null resolve)", async () => {
    const bytes = new Uint8Array([9]);
    const { api, notify } = stubApi(bytes);
    const saveDialog = vi.fn(async () => null);

    await expect(exportStoryToInkb(api, "/projects/my-story", saveDialog, nothingToSave)).resolves.toBeUndefined();
    expect(notify).not.toHaveBeenCalled();
  });

  describe("with unsaved files", () => {
    const bytes = new Uint8Array([1]);
    const save = (): ReturnType<typeof vi.fn<(n: string, b: Uint8Array) => Promise<string>>> =>
      vi.fn(async () => "/tmp/x.inkb");

    it("saves them if the author agrees, and exports what was saved", async () => {
      const { api, dispatch, notify } = stubApi(bytes, undefined, null, {
        unsaved: ["a.ink", "b.ink"],
      });
      const ask = vi.fn(async () => true);
      const dialog = save();
      await exportStoryToInkb(api, "/p/story", dialog, ask);

      expect(ask).toHaveBeenCalledWith(["a.ink", "b.ink"]);
      expect(dispatch.mock.calls.map(([command]) => command)).toEqual([
        "compile.run",
        "file.saveAll",
        "compile.run",
      ]);
      expect(dialog).toHaveBeenCalledOnce();
      expect(notify).not.toHaveBeenCalled();
    });

    it("neither saves nor exports if the author cancels", async () => {
      const { api, dispatch } = stubApi(bytes, undefined, null, { unsaved: ["a.ink"] });
      const dialog = save();
      await exportStoryToInkb(api, "/p/story", dialog, async () => false);

      expect(dispatch).not.toHaveBeenCalledWith("file.saveAll");
      expect(dialog).not.toHaveBeenCalled();
    });

    it("doesn't ask when the story doesn't compile", async () => {
      const { api, notify } = stubApi(null, { errors: 1, warnings: 0 }, null, {
        unsaved: ["a.ink"],
      });
      await exportStoryToInkb(api, "/p/story", save(), nothingToSave);
      expect(notify.mock.calls[0]?.[0].message).toContain("1 compile error(s)");
    });

    it("leaves a file that also changed on disk to the author", async () => {
      const { api, dispatch, notify } = stubApi(bytes, undefined, null, {
        unsaved: ["a.ink", "b.ink"],
        inConflict: ["b.ink"],
      });
      const dialog = save();
      await exportStoryToInkb(api, "/p/story", dialog, nothingToSave);

      expect(dispatch).not.toHaveBeenCalledWith("file.saveAll");
      expect(dialog).not.toHaveBeenCalled();
      expect(notify.mock.calls[0]?.[0].message).toContain("b.ink also changed on disk");
    });

    it("exports nothing if a file can't be saved", async () => {
      vi.useFakeTimers();
      try {
        const { api, notify } = stubApi(bytes, undefined, null, {
          unsaved: ["a.ink"],
          cannotSave: true,
        });
        const dialog = save();
        const done = exportStoryToInkb(api, "/p/story", dialog, async () => true);
        await vi.advanceTimersByTimeAsync(10_000);
        await done;

        expect(dialog).not.toHaveBeenCalled();
        expect(notify.mock.calls[0]?.[0].message).toContain("a.ink could not be saved");
      } finally {
        vi.useRealTimers();
      }
    });
  });
});
