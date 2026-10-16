import { describe, expect, it } from "vitest";

import {
  iniStyleOf,
  insertIniChild,
  parseIni,
  removeIniNode,
  replaceIniNode,
  serializeIni,
} from "./iniConfig";

describe("parseIni", () => {
  it("parses env files and ini sections", () => {
    const env = parseIni("export PORT=80\n# listen\nHOST=localhost\n");
    expect(env.ok).toBe(true);
    if (!env.ok) {
      return;
    }
    expect(env.document.children).toEqual([
      { kind: "pair", key: "PORT", value: "80" },
      { kind: "comment", text: "listen" },
      { kind: "pair", key: "HOST", value: "localhost" },
    ]);

    const ini = parseIni("[database]\nhost = 127.0.0.1\nport = 3306\n");
    expect(ini.ok).toBe(true);
    if (!ini.ok) {
      return;
    }
    expect(ini.document.children).toEqual([
      {
        kind: "section",
        name: "database",
        children: [
          { kind: "pair", key: "host", value: "127.0.0.1" },
          { kind: "pair", key: "port", value: "3306" },
        ],
      },
    ]);
  });

  it("rejects a line without an equals", () => {
    const result = parseIni("PORT 80\n");
    expect(result.ok).toBe(false);
  });
});

describe("serializeIni", () => {
  it("uses env or ini quoting", () => {
    const parsed = parseIni("PORT=80\nNOTE=hello world\n");
    expect(parsed.ok).toBe(true);
    if (!parsed.ok) {
      return;
    }
    expect(serializeIni(parsed.document, "env")).toBe('PORT=80\nNOTE="hello world"\n');
    expect(serializeIni(parsed.document, "ini")).toBe("PORT = 80\nNOTE = hello world\n");
  });
});

describe("ini tree edits", () => {
  it("updates a pair and inserts into a section", () => {
    const parsed = parseIni("[app]\nport=80\n");
    expect(parsed.ok).toBe(true);
    if (!parsed.ok) {
      return;
    }
    let document = replaceIniNode(parsed.document, [0, 0], { kind: "pair", key: "port", value: "443" });
    document = insertIniChild(document, [0], { kind: "pair", key: "name", value: "api" });
    document = removeIniNode(document, [0, 0]);
    expect(serializeIni(document, "ini")).toBe("[app]\nname = api\n");
  });
});

describe("iniStyleOf", () => {
  it("treats dotenv files as env", () => {
    expect(iniStyleOf(".env")).toBe("env");
    expect(iniStyleOf(".env.production")).toBe("env");
    expect(iniStyleOf("app.ini")).toBe("ini");
  });
});

describe("ini quoting round-trip", () => {
  it("keeps single-quoted .env values literal", () => {
    const parsed = parseIni("A='C:\\\\x'\n");
    if (!parsed.ok) throw new Error("parse");
    expect(serializeIni(parsed.document, "env")).toBe("A='C:\\\\x'\n");
  });

  it("does not add quotes to plain ini values with spaces or =", () => {
    const parsed = parseIni("[Unit]\nDescription = My service\nurl = http://a?b=c\n");
    if (!parsed.ok) throw new Error("parse");
    expect(serializeIni(parsed.document, "ini")).toBe(
      "[Unit]\nDescription = My service\nurl = http://a?b=c\n",
    );
  });

  it("writes double-quoted values back double-quoted", () => {
    const parsed = parseIni('name = "a b"\n');
    if (!parsed.ok) throw new Error("parse");
    expect(serializeIni(parsed.document, "ini")).toBe('name = "a b"\n');
  });
});
