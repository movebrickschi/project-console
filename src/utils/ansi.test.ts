import { describe, expect, it } from "vitest";

import { hasVisibleTerminalOutput, stripAnsi } from "./ansi";

describe("hasVisibleTerminalOutput", () => {
  it("ignores empty chunks and ConPTY cursor queries", () => {
    expect(hasVisibleTerminalOutput(new Uint8Array())).toBe(false);
    expect(hasVisibleTerminalOutput(new TextEncoder().encode("\u001b[6n"))).toBe(false);
    expect(hasVisibleTerminalOutput(new TextEncoder().encode("\u001b[?25h"))).toBe(false);
  });

  it("treats a PowerShell prompt as visible even when wrapped in CSI", () => {
    expect(hasVisibleTerminalOutput(new TextEncoder().encode("PS C:\\>"))).toBe(true);
    expect(
      hasVisibleTerminalOutput(new TextEncoder().encode("\u001b[6n\u001b[32mPS C:\\>\u001b[0m")),
    ).toBe(true);
  });
});

describe("stripAnsi", () => {
  it("drops CSI 6n", () => {
    expect(stripAnsi("\u001b[6nPS>")).toBe("PS>");
  });
});
