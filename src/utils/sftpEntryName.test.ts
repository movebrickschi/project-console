import { describe, expect, it } from "vitest";

import { validateRemoteEntryName } from "./sftpEntryName";

describe("validateRemoteEntryName", () => {
  it("accepts a plain file name", () => {
    expect(validateRemoteEntryName(" notes.txt ")).toBeNull();
  });

  it("rejects empty, dots and path separators", () => {
    expect(validateRemoteEntryName("")).not.toBeNull();
    expect(validateRemoteEntryName(".")).not.toBeNull();
    expect(validateRemoteEntryName("..")).not.toBeNull();
    expect(validateRemoteEntryName("a/b")).not.toBeNull();
    expect(validateRemoteEntryName("a\\b")).not.toBeNull();
  });
});
