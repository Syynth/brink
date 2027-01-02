import { ensureSyntaxTree } from "@codemirror/language";
import { EditorState } from "@codemirror/state";
import { EditorView } from "@codemirror/view";
import { afterEach, describe, expect, it, vi } from "vitest";
import { inktHighlighting, inktLanguage } from "@brink/studio-ui";

/**
 * With two copies of `@lezer/common` installed, the highlighter reads another
 * library's data and throws. CodeMirror catches that, so the only sign was a
 * dump without colours.
 */
describe("the colours of the compiled output", () => {
  afterEach(() => vi.restoreAllMocks());

  it("gives each kind of token its class", () => {
    const errors = vi.spyOn(console, "error").mockImplementation(() => {});
    const state = EditorState.create({
      doc: '(story\n  (line "hello" 12))\n',
      extensions: [inktLanguage, inktHighlighting],
    });
    ensureSyntaxTree(state, state.doc.length, 5000);
    const view = new EditorView({ state, parent: document.body });
    const text = (kind: string) =>
      [...view.dom.querySelectorAll(`.tok-${kind}`)].map((token) => token.textContent);

    expect(text("keyword")).toEqual(["story", "line"]);
    expect(text("string")).toEqual(['"hello"']);
    expect(text("number")).toEqual(["12"]);
    expect(errors).not.toHaveBeenCalled();
    view.destroy();
  });
});
