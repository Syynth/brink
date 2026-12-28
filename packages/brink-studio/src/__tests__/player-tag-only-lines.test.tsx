/**
 * A line of only tags (#3794) in the Player: nothing at all while line tags
 * are hidden, only its tags once they are shown.
 */
import { afterEach, describe, expect, it } from "vitest";
import { act, createElement } from "react";
import { createRoot, type Root } from "react-dom/client";
import { CommandRegistry, ShellProvider } from "@brink/studio-shell";
import { createStudioStore } from "@brink/studio-store";
import { PlayerPane, StoreProvider, playerRef } from "@brink/studio-ui";

(globalThis as Record<string, unknown>).IS_REACT_ACT_ENVIRONMENT = true;

let root: Root | null = null;
let container: HTMLDivElement | null = null;

afterEach(() => {
  act(() => root?.unmount());
  container?.remove();
  root = null;
  container = null;
  window.localStorage.clear();
});

describe("a line of only tags in the Player", () => {
  it("adds no row until line tags are shown, and then only its tags", () => {
    const store = createStudioStore();
    store.setState({
      sessionStatus: "running",
      sessionText: ["Hello", ""],
      sessionLines: [
        { text: "Hello", kind: "line" as const, tags: [] },
        { text: "", kind: "line" as const, tags: ["later"] },
      ],
    } as never);
    container = document.createElement("div");
    document.body.appendChild(container);
    root = createRoot(container);
    const pane = createElement(PlayerPane, { doc: playerRef(), groupId: "group-1", active: true });
    act(() => {
      root!.render(
        createElement(
          ShellProvider,
          { commands: new CommandRegistry(), children: null } as never,
          createElement(StoreProvider, { store, children: pane } as never),
        ),
      );
    });
    const rows = () => Array.from(container!.querySelectorAll(".player-line-row"));
    expect(rows().map((r) => r.textContent)).toEqual(["Hello"]);

    act(() => container!.querySelector<HTMLButtonElement>(".player-tags-btn")!.click());
    expect(rows().map((r) => r.textContent)).toEqual(["Hello", "#later"]);
    expect(rows()[1].querySelector("p")).toBeNull();
  });
});
