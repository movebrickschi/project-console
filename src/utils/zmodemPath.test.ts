import { describe, expect, it } from "vitest";

import { sanitizeTransferName, uniquifyFileName } from "./zmodemPath";

describe("sanitizeTransferName", () => {
  it("keeps a plain file name", () => {
    expect(sanitizeTransferName("notes.txt")).toBe("notes.txt");
  });

  it("drops directory components from an absolute or relative path", () => {
    expect(sanitizeTransferName("/etc/passwd")).toBe("passwd");
    expect(sanitizeTransferName("..\\secret.key")).toBe("secret.key");
  });

  it("replaces characters that cannot live in a path segment", () => {
    expect(sanitizeTransferName("a<b>:c?.log")).toBe("a_b__c_.log");
  });

  it("refuses reserved Windows device names", () => {
    expect(sanitizeTransferName("CON")).toBe("download");
    expect(sanitizeTransferName("com1.txt")).toBe("download");
  });

  it("falls back when the name is empty after cleaning", () => {
    expect(sanitizeTransferName("///")).toBe("download");
    expect(sanitizeTransferName("...")).toBe("download");
  });
});

describe("uniquifyFileName", () => {
  it("returns the original name when it is free", () => {
    expect(uniquifyFileName("a.txt", new Set())).toBe("a.txt");
  });

  it("inserts a numeric suffix before the extension", () => {
    expect(uniquifyFileName("a.txt", new Set(["a.txt"]))).toBe("a (1).txt");
    expect(uniquifyFileName("a.txt", new Set(["a.txt", "a (1).txt"]))).toBe("a (2).txt");
  });
});
