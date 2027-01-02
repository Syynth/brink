// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from "vitest";
import { act, createElement } from "react";
import { createRoot, type Root } from "react-dom/client";
import { OutsideFolderSettings } from "../OutsideFolderSettings.js";
import type { OutsideFolder } from "../tauri-provider.js";

(globalThis as Record<string, unknown>).IS_REACT_ACT_ENVIRONMENT = true;

let root: Root | null = null;
const container = document.createElement("div");

afterEach(() => act(() => root?.unmount()));

async function mount(
  folders: () => Promise<OutsideFolder[]>,
  answer = vi.fn(async (_folder: string, _allowed: boolean) => {}),
): Promise<typeof answer> {
  root = createRoot(container);
  await act(async () => {
    root!.render(createElement(OutsideFolderSettings, { api: { folders, answer } }));
  });
  return answer;
}

describe("Settings › Outside folders", () => {
  it("says so when there are none", async () => {
    await mount(async () => []);
    expect(container.textContent).toContain("None");
  });

  it("lists the folders, and saves a changed answer", async () => {
    const folders: OutsideFolder[] = [
      { folder: "/a", allowed: true },
      { folder: "/b", allowed: null },
    ];
    const answer = await mount(
      async () => [...folders],
      vi.fn(async (_folder: string, allowed: boolean) => {
        folders[1] = { folder: "/b", allowed };
      }),
    );
    const toggles = (): boolean[] =>
      [...container.querySelectorAll("input")].map((input) => input.checked);
    expect(toggles()).toEqual([true, false]);
    await act(async () => container.querySelectorAll("input")[1]?.click());
    expect(answer).toHaveBeenCalledWith("/b", true);
    expect(toggles()).toEqual([true, true]);
  });

  it("shows why an answer wasn't saved", async () => {
    await mount(
      async () => [{ folder: "/a", allowed: false }],
      vi.fn(() => Promise.reject(new Error("disk full"))),
    );
    await act(async () => container.querySelector("input")?.click());
    expect(container.textContent).toContain("disk full");
  });
});
