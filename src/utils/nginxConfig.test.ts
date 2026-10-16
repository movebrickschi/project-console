import { describe, expect, it } from "vitest";

import {
  defaultNginxPath,
  formatNginxArgs,
  insertNginxChild,
  nginxBlockLabel,
  nginxOutline,
  parseNginx,
  parseNginxArgs,
  removeNginxNode,
  replaceNginxNode,
  serializeNginx,
} from "./nginxConfig";

const SAMPLE = `
user nginx;
worker_processes auto;
# pid 文件
pid /run/nginx.pid;

events {
    worker_connections 1024;
}

http {
    include mime.types;
    sendfile on;

    upstream backend {
        server 127.0.0.1:8080;
        keepalive 32;
    }

    server {
        listen 80;
        server_name example.com www.example.com;

        location / {
            root /usr/share/nginx/html;
            index index.html;
        }

        location /api {
            proxy_pass http://backend;
            proxy_set_header Host $host;
        }

        location ~ \\.php$ {
            fastcgi_pass unix:/run/php/php-fpm.sock;
        }
    }
}
`;

describe("parseNginx", () => {
  it("keeps ${var} and mid-word # inside one argument", () => {
    const result = parseNginx("location / {\n    proxy_pass http://${backend}/a#b;\n}\n");
    expect(result.ok).toBe(true);
    if (result.ok) {
      expect(serializeNginx(result.document)).toBe(
        "location / {\n    proxy_pass http://${backend}/a#b;\n}\n",
      );
    }
  });

  it("parses nested http/server/location blocks and keeps comments", () => {
    const result = parseNginx(SAMPLE);
    expect(result.ok).toBe(true);
    if (!result.ok) {
      return;
    }
    expect(result.document.children.map((node) => node.kind + ":" + ("name" in node ? node.name : node.text))).toEqual([
      "directive:user",
      "directive:worker_processes",
      "comment:pid 文件",
      "directive:pid",
      "block:events",
      "block:http",
    ]);

    const http = result.document.children[5];
    expect(http?.kind).toBe("block");
    if (http?.kind !== "block") {
      return;
    }
    const server = http.children.find((node) => node.kind === "block" && node.name === "server");
    expect(server?.kind).toBe("block");
    if (server?.kind !== "block") {
      return;
    }
    expect(nginxBlockLabel(server)).toBe("server example.com www.example.com");
    expect(server.children.filter((node) => node.kind === "block")).toHaveLength(3);
  });

  it("keeps quoted strings and if-conditions as single arguments", () => {
    const result = parseNginx(`
      if ($http_user_agent ~* "msie") {
        return 403;
      }
      add_header Content-Disposition 'attachment; filename="a.zip"';
    `);
    expect(result.ok).toBe(true);
    if (!result.ok) {
      return;
    }
    const ifBlock = result.document.children[0];
    expect(ifBlock).toEqual({
      kind: "block",
      name: "if",
      args: ['($http_user_agent ~* "msie")'],
      children: [{ kind: "directive", name: "return", args: ["403"] }],
    });
    const header = result.document.children[1];
    expect(header).toEqual({
      kind: "directive",
      name: "add_header",
      args: ["Content-Disposition", `'attachment; filename="a.zip"'`],
    });
  });

  it("reports a missing semicolon at end of file", () => {
    const result = parseNginx("listen 80");
    expect(result.ok).toBe(false);
    if (result.ok) {
      return;
    }
    expect(result.message).toContain("缺少分号");
  });

  it("reports unclosed blocks", () => {
    const result = parseNginx("http {\n  server {\n    listen 80;\n");
    expect(result.ok).toBe(false);
    if (result.ok) {
      return;
    }
    expect(result.message).toContain("}");
  });
});

describe("serializeNginx", () => {
  it("round-trips the AST of a realistic config", () => {
    const first = parseNginx(SAMPLE);
    expect(first.ok).toBe(true);
    if (!first.ok) {
      return;
    }
    const text = serializeNginx(first.document);
    const second = parseNginx(text);
    expect(second).toEqual(first);
    expect(text).toContain("    server {");
    expect(text.endsWith("\n")).toBe(true);
  });
});

describe("nginx tree edits", () => {
  it("replaces a directive and inserts a location template", () => {
    const parsed = parseNginx("server { listen 80; }\n");
    expect(parsed.ok).toBe(true);
    if (!parsed.ok) {
      return;
    }
    let document = replaceNginxNode(parsed.document, [0, 0], {
      kind: "directive",
      name: "listen",
      args: ["443", "ssl"],
    });
    document = insertNginxChild(document, [0], {
      kind: "block",
      name: "location",
      args: ["/api"],
      children: [{ kind: "directive", name: "proxy_pass", args: ["http://backend"] }],
    });
    const text = serializeNginx(document);
    expect(text).toBe(
      [
        "server {",
        "    listen 443 ssl;",
        "    location /api {",
        "        proxy_pass http://backend;",
        "    }",
        "}",
        "",
      ].join("\n"),
    );
  });

  it("removes a nested block by path", () => {
    const parsed = parseNginx("http { server { listen 80; } }\n");
    expect(parsed.ok).toBe(true);
    if (!parsed.ok) {
      return;
    }
    const document = removeNginxNode(parsed.document, [0, 0]);
    expect(serializeNginx(document)).toBe("http {\n}\n");
  });

  it("builds an outline of blocks only", () => {
    const parsed = parseNginx(SAMPLE);
    expect(parsed.ok).toBe(true);
    if (!parsed.ok) {
      return;
    }
    const labels = nginxOutline(parsed.document.children).map((item) => `${item.depth}:${item.label}`);
    expect(labels).toEqual([
      "0:events",
      "0:http",
      "1:upstream backend",
      "1:server example.com www.example.com",
      "2:location /",
      "2:location /api",
      "2:location ~ \\.php$",
    ]);
  });

  it("defaults into a lone root server block", () => {
    const parsed = parseNginx("server { listen 80; }\n");
    expect(parsed.ok).toBe(true);
    if (!parsed.ok) {
      return;
    }
    expect(defaultNginxPath(parsed.document)).toEqual([0]);
    const full = parseNginx("user nginx;\nhttp { server { listen 80; } }\n");
    expect(full.ok).toBe(true);
    if (!full.ok) {
      return;
    }
    expect(defaultNginxPath(full.document)).toEqual([]);
  });
});

describe("parseNginxArgs", () => {
  it("splits on spaces but keeps quotes and parentheses", () => {
    expect(parseNginxArgs(`80 default_server`)).toEqual(["80", "default_server"]);
    expect(parseNginxArgs(`($uri ~ "foo bar")`)).toEqual(['($uri ~ "foo bar")']);
    expect(formatNginxArgs(["Host", "$host"])).toBe("Host $host");
  });
});
