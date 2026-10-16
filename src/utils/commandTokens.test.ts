import { describe, expect, it } from "vitest";

import { replaceToken, tokenizeCommand } from "./commandTokens";

describe("tokenizeCommand", () => {
  it("splits on whitespace and keeps quoted fields", () => {
    const tokens = tokenizeCommand(`scp user@host:/var/log "file name.txt"`);
    expect(tokens.map((token) => token.text)).toEqual([
      "scp",
      "user@host:/var/log",
      `"file name.txt"`,
    ]);
  });

  it("replaces a selected field", () => {
    const command = "ls -la /tmp";
    const tokens = tokenizeCommand(command);
    expect(replaceToken(command, tokens[2]!, "/var")).toBe("ls -la /var");
  });
});

describe("tokenizeCommand mid-token quotes", () => {
  it("keeps a quoted value after = in one field", () => {
    expect(tokenizeCommand('run --name="a b" x').map((token) => token.text)).toEqual([
      "run",
      '--name="a b"',
      "x",
    ]);
  });
});
