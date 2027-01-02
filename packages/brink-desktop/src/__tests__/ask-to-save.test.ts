// @vitest-environment jsdom
import { afterEach, describe, expect, it } from "vitest";
import { askToSave } from "../ask-to-save.js";

const overlays = (): NodeListOf<Element> => document.querySelectorAll("#ask-to-save-overlay");
const click = (selector: string): void =>
  document.querySelector<HTMLButtonElement>(`#ask-to-save-overlay ${selector}`)?.click();

describe("askToSave", () => {
  afterEach(() => document.body.replaceChildren());

  it("names the files and answers yes to Save and Export", async () => {
    const answer = askToSave(["a.ink", "b/<i>.ink"]);
    const text = overlays()[0]?.textContent ?? "";
    expect(text).toContain("Save these 2 files first?");
    expect(text).toContain("b/<i>.ink");
    click(".np-create");
    await expect(answer).resolves.toBe(true);
    expect(overlays()).toHaveLength(0);
  });

  it("answers no to Cancel and to Escape", async () => {
    const cancelled = askToSave(["a.ink"]);
    click(".np-cancel");
    await expect(cancelled).resolves.toBe(false);

    const escaped = askToSave(["a.ink"]);
    document.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape" }));
    await expect(escaped).resolves.toBe(false);
  });

  it("shows one question at a time", async () => {
    const first = askToSave(["a.ink"]);
    const second = askToSave(["b.ink"]);
    await expect(first).resolves.toBe(false);
    expect(overlays()).toHaveLength(1);
    click(".np-create");
    await expect(second).resolves.toBe(true);
  });
});
