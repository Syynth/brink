import { describe, expect, it } from "vitest";

import { ElementType, classifyLine } from "../element-type.js";

// The fallback that colours a line before the compiler has seen it has to
// agree with `brink-syntax` on what a header is (#3966).
describe("classifyLine on equals signs", () => {
  it.each(["= foo", "=foo", "  = foo(x)", "= 3rd", "= _a"])("takes %j as a stitch", (line) => {
    expect(classifyLine(line).type).toBe(ElementType.StitchHeader);
  });

  it.each(["= 3", "= 3 b", "= = foo", "=> foo", "= {x}", "= \\x"])("takes %j as text", (line) => {
    expect(classifyLine(line).type).toBe(ElementType.NarrativeText);
  });

  it("takes a header after a dash as the gather it follows", () => {
    expect(classifyLine("- == foo").type).toBe(ElementType.Gather);
  });
});
