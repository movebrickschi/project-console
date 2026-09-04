import { describe, expect, it } from "vitest";

import { findTextMatches, highlightSegments } from "./textSearch";

describe("findTextMatches", () => {
  it("returns nothing for a blank query or empty haystack", () => {
    expect(findTextMatches("error one", "")).toEqual([]);
    expect(findTextMatches("error one", "   ")).toEqual([]);
    expect(findTextMatches("", "error")).toEqual([]);
  });

  it("finds case-insensitive non-overlapping hits", () => {
    expect(findTextMatches("Error one\nINFO\nerror two", "ERROR")).toEqual([
      { start: 0, end: 5 },
      { start: 15, end: 20 },
    ]);
  });

  it("treats regex metacharacters as literal text", () => {
    expect(findTextMatches("status=200 (ok)", "(ok)")).toEqual([{ start: 11, end: 15 }]);
  });
});

describe("highlightSegments", () => {
  it("keeps the whole string when nothing matches", () => {
    expect(highlightSegments("plain log", [])).toEqual([{ text: "plain log", matchIndex: null }]);
  });

  it("splits ordinary text around each hit", () => {
    const text = "error one\ninfo\nerror two";
    const matches = findTextMatches(text, "error");
    expect(highlightSegments(text, matches)).toEqual([
      { text: "error", matchIndex: 0 },
      { text: " one\ninfo\n", matchIndex: null },
      { text: "error", matchIndex: 1 },
      { text: " two", matchIndex: null },
    ]);
  });
});
