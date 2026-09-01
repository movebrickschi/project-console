import { describe, expect, it } from "vitest";

import {
  jsonDeleteAt,
  jsonInsertChild,
  jsonRenameKey,
  jsonSetAt,
  parseStructured,
  serializeStructured,
} from "./jsonTree";

describe("parseStructured", () => {
  it("parses json objects and empty files", () => {
    expect(parseStructured('{"port":80}', "json")).toEqual({ ok: true, value: { port: 80 } });
    expect(parseStructured("", "json")).toEqual({ ok: true, value: {} });
    expect(parseStructured("{", "json").ok).toBe(false);
  });

  it("parses yaml mappings", () => {
    const result = parseStructured("port: 80\nname: api\n", "yaml");
    expect(result).toEqual({ ok: true, value: { port: 80, name: "api" } });
    expect(parseStructured("foo: [unterminated", "yaml").ok).toBe(false);
  });
});

describe("serializeStructured", () => {
  it("round-trips a json object", () => {
    const value = { port: 80, tags: ["a", "b"] };
    const text = serializeStructured(value, "json");
    expect(parseStructured(text, "json")).toEqual({ ok: true, value });
    expect(text.endsWith("\n")).toBe(true);
  });

  it("round-trips a yaml mapping", () => {
    const value = { port: 80, name: "api" };
    const text = serializeStructured(value, "yaml");
    expect(parseStructured(text, "yaml")).toEqual({ ok: true, value });
    expect(text).toContain("port: 80");
  });
});

describe("json tree edits", () => {
  it("sets, renames, inserts and deletes", () => {
    let value: unknown = { port: 80, nested: { host: "localhost" } };
    value = jsonSetAt(value, ["port"], 443);
    expect(value).toEqual({ port: 443, nested: { host: "localhost" } });
    value = jsonRenameKey(value, [], "port", "listen");
    expect(value).toEqual({ listen: 443, nested: { host: "localhost" } });
    value = jsonInsertChild(value, ["nested"], "debug", "log");
    value = jsonDeleteAt(value, ["nested", "host"]);
    expect(value).toEqual({ listen: 443, nested: { log: "debug" } });
  });
});
