import { describe, expect, it } from "vitest";

import { languageExtension } from "./codeEditor";

describe("languageExtension", () => {
  it("returns a real language package for known languages and nothing for plain text", () => {
    expect(languageExtension("plain")).toEqual([]);
    expect(languageExtension("nginx")).not.toEqual([]);
    expect(languageExtension("json")).not.toEqual([]);
    expect(languageExtension("typescript")).not.toEqual([]);
  });
});
