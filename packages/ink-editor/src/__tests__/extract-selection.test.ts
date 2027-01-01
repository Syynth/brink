import { describe, expect, it } from "vitest";
import { EditorState } from "@codemirror/state";
import { extractSelection } from "../extract-actions.js";

const DOC = "One.\nTwo.\nThree.\n";

function selected(from: number, to: number): string {
  const state = EditorState.create({ doc: DOC, selection: { anchor: from, head: to } });
  const { start, end } = extractSelection(state);
  return DOC.slice(start, end);
}

describe("extractSelection", () => {
  it("widens to whole lines", () => {
    expect(selected(DOC.indexOf("ne."), DOC.indexOf("wo."))).toBe("One.\nTwo.");
  });

  it("leaves out a line that the selection only reaches the start of", () => {
    expect(selected(0, DOC.indexOf("Three."))).toBe("One.\nTwo.\n");
    // The same selection, dragged upwards.
    expect(selected(DOC.indexOf("Three."), 0)).toBe("One.\nTwo.\n");
  });
});
