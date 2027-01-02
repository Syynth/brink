import assert from "node:assert/strict";
import { describe, it } from "node:test";

import { findOrderProblems } from "./check-release-order.mjs";

const needs = (name) => ({ name, req: "^1.0.0", kind: null });
const tests = (name, req = "^1.0.0") => ({ name, req, kind: "dev" });
const crate = (name, dependencies = [], publish = null) => ({ name, dependencies, publish });

describe("findOrderProblems", () => {
  it("finds a dev-dependency that would be published later", () => {
    const packages = [crate("ir", [tests("syntax")]), crate("syntax")];
    assert.deepEqual(findOrderProblems(packages), [["ir", "syntax"]]);
  });

  it("accepts one without a version", () => {
    assert.deepEqual(findOrderProblems([crate("ir", [tests("syntax", "*")]), crate("syntax")]), []);
  });

  it("accepts one that is published first anyway", () => {
    const packages = [
      crate("ide", [needs("db"), tests("syntax")]),
      crate("db", [needs("syntax")]),
      crate("syntax"),
    ];
    assert.deepEqual(findOrderProblems(packages), []);
  });

  it("ignores other people's crates, and ours that aren't published", () => {
    const packages = [crate("ir", [tests("insta")]), crate("harness", [tests("ir")], [])];
    assert.deepEqual(findOrderProblems(packages), []);
  });
});
