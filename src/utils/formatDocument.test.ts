import { describe, expect, it } from "vitest";

import { formatDocument, supportsFormat } from "./formatDocument";

describe("supportsFormat", () => {
  it("covers structured and markup languages", () => {
    expect(supportsFormat("json")).toBe(true);
    expect(supportsFormat("nginx")).toBe(true);
    expect(supportsFormat("html")).toBe(true);
    expect(supportsFormat("css")).toBe(true);
    expect(supportsFormat("python")).toBe(false);
    expect(supportsFormat("plain")).toBe(false);
  });
});

describe("formatDocument", () => {
  it("pretty-prints json", () => {
    const result = formatDocument('{"a":1,"b":[2,3]}', "json");
    expect(result).toEqual({
      ok: true,
      text: ['{', '  "a": 1,', '  "b": [', "    2,", "    3", "  ]", "}", ""].join("\n"),
    });
  });

  it("pretty-prints yaml and nginx", () => {
    const yaml = formatDocument("port: 80\nname: api", "yaml");
    expect(yaml.ok).toBe(true);
    if (yaml.ok) {
      expect(yaml.text).toContain("port: 80");
      expect(yaml.text).toContain("name: api");
    }

    const nginx = formatDocument("server{listen 80;location /{root /var/www;}}", "nginx");
    expect(nginx.ok).toBe(true);
    if (nginx.ok) {
      expect(nginx.text).toBe(
        ["server {", "    listen 80;", "    location / {", "        root /var/www;", "    }", "}", ""].join("\n"),
      );
    }
  });

  it("pretty-prints env and ini using the file name", () => {
    const env = formatDocument("PORT=80\nNOTE=hello world", "ini", ".env");
    expect(env).toEqual({ ok: true, text: 'PORT=80\nNOTE="hello world"\n' });
    const ini = formatDocument("[db]\nhost=localhost", "ini", "app.ini");
    expect(ini).toEqual({ ok: true, text: "[db]\nhost = localhost\n" });
  });

  it("pretty-prints xml and html void tags", () => {
    const xml = formatDocument('<root><a attr="1"><b>x</b></a></root>', "xml");
    expect(xml).toEqual({
      ok: true,
      text: [
        "<root>",
        '    <a attr="1">',
        "        <b>",
        "            x",
        "        </b>",
        "    </a>",
        "</root>",
        "",
      ].join("\n"),
    });

    const html = formatDocument('<div><img src="a.png"><br><p>hi</p></div>', "html");
    expect(html.ok).toBe(true);
    if (html.ok) {
      expect(html.text).toContain('<img src="a.png">');
      expect(html.text).toContain("<br>");
      expect(html.text).toContain("    <p>");
      expect(html.text).not.toContain("</img>");
      expect(html.text).not.toContain("</br>");
    }
  });

  it("keeps css pseudo-classes and urls intact", () => {
    const result = formatDocument(
      "a:hover,li::before{background:url(http://x/y.png);color:red}",
      "css",
    );
    expect(result.ok).toBe(true);
    const text = result.ok ? result.text : "";
    expect(text).toContain("a:hover, li::before {");
    expect(text).toContain("background: url(http://x/y.png);");
    expect(text).toContain("color: red;");
  });

  it("pretty-prints css and sql", () => {
    const css = formatDocument("body{margin:0 auto;color:#333}div{display:flex}", "css");
    expect(css).toEqual({
      ok: true,
      text: [
        "body {",
        "    margin: 0 auto;",
        "    color: #333;",
        "}",
        "div {",
        "    display: flex;",
        "}",
        "",
      ].join("\n"),
    });

    const sql = formatDocument("select id,name from users where id=1 and name='a'", "sql");
    expect(sql.ok).toBe(true);
    if (sql.ok) {
      expect(sql.text).toBe(
        ["SELECT id, name", "FROM users", "WHERE id = 1", "    AND name = 'a'", ""].join("\n"),
      );
    }
  });

  it("reports parse errors and leaves unsupported languages alone", () => {
    const json = formatDocument("{", "json");
    expect(json.ok).toBe(false);
    if (!json.ok) {
      expect(json.message.length).toBeGreaterThan(0);
    }
    expect(formatDocument("print('x')", "python")).toEqual({
      ok: false,
      message: "Python 暂不支持自动格式化",
    });
    expect(formatDocument("", "json")).toEqual({ ok: true, text: "" });
  });
});
