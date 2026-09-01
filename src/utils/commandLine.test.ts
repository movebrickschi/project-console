import { describe, expect, it } from "vitest";

import {
  formatCommandLine,
  formatShellCommandLine,
  isExactlyOneLine,
  looksLikeShellScript,
  parseCommandLine,
} from "./commandLine";

describe("parseCommandLine", () => {
  it("splits the lines people actually paste", () => {
    expect(parseCommandLine("pnpm run dev")).toEqual({
      program: "pnpm",
      args: ["run", "dev"],
    });
    expect(parseCommandLine("  cargo   run   --release  ")).toEqual({
      program: "cargo",
      args: ["run", "--release"],
    });
    expect(parseCommandLine("")).toEqual({ program: "", args: [] });
    expect(parseCommandLine("   ")).toEqual({ program: "", args: [] });
  });

  it("keeps a quoted run together instead of splitting it on the space", () => {
    expect(parseCommandLine('node "my script.js" --port 3000')).toEqual({
      program: "node",
      args: ["my script.js", "--port", "3000"],
    });
    expect(parseCommandLine(`python -c 'print("hi there")'`)).toEqual({
      program: "python",
      args: ["-c", 'print("hi there")'],
    });
    // A quote closing immediately is still an argument the daemon must receive.
    expect(parseCommandLine('app --name ""')).toEqual({
      program: "app",
      args: ["--name", ""],
    });
  });

  it("leaves Windows paths alone, backslashes and all", () => {
    expect(parseCommandLine('"C:\\Program Files\\nodejs\\node.exe" .\\server.js')).toEqual({
      program: "C:\\Program Files\\nodejs\\node.exe",
      args: [".\\server.js"],
    });
    expect(parseCommandLine("C:\\tools\\pnpm.cmd dev")).toEqual({
      program: "C:\\tools\\pnpm.cmd",
      args: ["dev"],
    });
  });

  it("treats a quote that opens mid-token as grouping, not as text", () => {
    expect(parseCommandLine('--flag="a b" tail')).toEqual({
      program: "--flag=a b",
      args: ["tail"],
    });
  });
});

describe("formatCommandLine", () => {
  it("quotes only what would otherwise be re-split", () => {
    expect(formatCommandLine("pnpm", ["run", "dev"])).toBe("pnpm run dev");
    expect(formatCommandLine("node", ["my script.js"])).toBe('node "my script.js"');
    expect(formatCommandLine("app", [""])).toBe('app ""');
    expect(formatCommandLine("", [])).toBe("");
  });

  it("reaches for the quote character the value does not already contain", () => {
    expect(formatCommandLine("echo", ['say "hi"'])).toBe(`echo 'say "hi"'`);
    expect(formatCommandLine("echo", ["it's here"])).toBe(`echo "it's here"`);
  });
});

describe("formatShellCommandLine", () => {
  it("keeps a whole script as typed when there are no extra args", () => {
    expect(formatShellCommandLine("npm install && npm run dev:sit", [])).toBe(
      "npm install && npm run dev:sit",
    );
  });

  it("rejoins a form-split line without quoting operators", () => {
    expect(formatShellCommandLine("npm", ["install", "&&", "npm", "run", "dev:sit"])).toBe(
      "npm install && npm run dev:sit",
    );
  });
});

describe("looksLikeShellScript", () => {
  it("spots the operators that only a shell will honour", () => {
    expect(looksLikeShellScript("npm install && npm run dev:sit")).toBe(true);
    expect(looksLikeShellScript("cargo test | rg fail")).toBe(true);
    expect(looksLikeShellScript("npm run dev:sit")).toBe(false);
    expect(looksLikeShellScript("echo a&b")).toBe(false);
  });
});

describe("round tripping", () => {
  it("survives every shape the form can produce", () => {
    const cases: [string, string[]][] = [
      ["pnpm", ["run", "dev"]],
      ["C:\\Program Files\\nodejs\\node.exe", ["--inspect", ".\\a b\\server.js"]],
      ["python", ["-c", 'print("hi")']],
      ["app", ["", "--flag"]],
      ["", []],
    ];
    for (const [program, args] of cases) {
      expect(isExactlyOneLine(program, args)).toBe(true);
      expect(parseCommandLine(formatCommandLine(program, args))).toEqual({ program, args });
    }
  });

  it("reports the shapes one line cannot carry", () => {
    // Both quote characters in one value leaves nothing to wrap it with.
    expect(isExactlyOneLine("echo", [`mix "double" and 'single'`])).toBe(false);
    // Arguments with no program would come back as a program.
    expect(isExactlyOneLine("", ["run"])).toBe(false);
  });
});
