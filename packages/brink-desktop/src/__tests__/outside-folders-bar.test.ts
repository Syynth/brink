// @vitest-environment jsdom
import { describe, expect, it, vi } from "vitest";
import { renderOutsideFoldersBar } from "../outside-folders-bar.js";

describe("the question", () => {
  it("names the folder and passes the answer on", async () => {
    const host = document.createElement("div");
    const answers: [string, boolean][] = [];
    const save = async (folder: string, allowed: boolean): Promise<void> => {
      answers.push([folder, allowed]);
    };
    renderOutsideFoldersBar(host, ["/a/<b>", "/c"], save);
    expect(host.textContent).toContain("/a/<b>");
    const buttons = [...host.querySelectorAll("button")];
    expect(buttons.map((button) => button.textContent)).toEqual([
      "Allow",
      "Don't allow",
      "Allow",
      "Don't allow",
    ]);
    buttons[0]?.click();
    buttons[3]?.click();
    expect(answers).toEqual([
      ["/a/<b>", true],
      ["/c", false],
    ]);
    renderOutsideFoldersBar(host, [], save);
    expect(host.childElementCount).toBe(0);
  });

  it("says so if the answer can't be saved", async () => {
    const host = document.createElement("div");
    renderOutsideFoldersBar(host, ["/a"], () => Promise.reject(new Error("disk full")));
    host.querySelector("button")?.click();
    await vi.waitFor(() => expect(host.textContent).toContain("disk full"));
  });
});
