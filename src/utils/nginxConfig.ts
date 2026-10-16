/**
 * Nginx 配置的解析、序列化与树操作。
 *
 * 可视化编辑器用这份 AST 当唯一结构；写回时按 4 空格缩进重排。
 * 注释会保留，空行与对齐不会。解析失败时调用方应退回源码模式。
 */

export type NginxNode =
  | { kind: "comment"; text: string }
  | { kind: "directive"; name: string; args: string[] }
  | { kind: "block"; name: string; args: string[]; children: NginxNode[] };

export interface NginxDocument {
  children: NginxNode[];
}

export interface NginxParseOk {
  ok: true;
  document: NginxDocument;
}

export interface NginxParseErr {
  ok: false;
  message: string;
  line: number;
  column: number;
}

export type NginxParseResult = NginxParseOk | NginxParseErr;

export interface NginxOutlineItem {
  path: number[];
  depth: number;
  label: string;
  kind: "block";
}

export interface NginxDirectiveHint {
  name: string;
  placeholder: string;
}

export interface NginxBlockHint {
  id: string;
  label: string;
  name: string;
}

const DIRECTIVE_HINTS: Record<string, NginxDirectiveHint[]> = {
  "": [
    { name: "user", placeholder: "nginx" },
    { name: "worker_processes", placeholder: "auto" },
    { name: "error_log", placeholder: "/var/log/nginx/error.log" },
    { name: "pid", placeholder: "/run/nginx.pid" },
    { name: "include", placeholder: "/etc/nginx/modules-enabled/*.conf" },
    { name: "worker_rlimit_nofile", placeholder: "65535" },
  ],
  events: [
    { name: "worker_connections", placeholder: "1024" },
    { name: "multi_accept", placeholder: "on" },
    { name: "use", placeholder: "epoll" },
  ],
  http: [
    { name: "include", placeholder: "mime.types" },
    { name: "default_type", placeholder: "application/octet-stream" },
    { name: "sendfile", placeholder: "on" },
    { name: "keepalive_timeout", placeholder: "65" },
    { name: "gzip", placeholder: "on" },
    { name: "client_max_body_size", placeholder: "20m" },
    { name: "access_log", placeholder: "/var/log/nginx/access.log" },
    { name: "error_log", placeholder: "/var/log/nginx/error.log" },
    { name: "resolver", placeholder: "127.0.0.1" },
  ],
  server: [
    { name: "listen", placeholder: "80" },
    { name: "server_name", placeholder: "example.com" },
    { name: "root", placeholder: "/usr/share/nginx/html" },
    { name: "index", placeholder: "index.html" },
    { name: "charset", placeholder: "utf-8" },
    { name: "ssl_certificate", placeholder: "/etc/nginx/certs/fullchain.pem" },
    { name: "ssl_certificate_key", placeholder: "/etc/nginx/certs/privkey.pem" },
    { name: "error_page", placeholder: "404 /404.html" },
    { name: "client_max_body_size", placeholder: "20m" },
    { name: "access_log", placeholder: "/var/log/nginx/access.log" },
  ],
  location: [
    { name: "proxy_pass", placeholder: "http://backend" },
    { name: "proxy_set_header", placeholder: "Host $host" },
    { name: "root", placeholder: "/usr/share/nginx/html" },
    { name: "alias", placeholder: "/var/www/static" },
    { name: "try_files", placeholder: "$uri $uri/ /index.html" },
    { name: "index", placeholder: "index.html" },
    { name: "return", placeholder: "301 https://$host$request_uri" },
    { name: "expires", placeholder: "7d" },
    { name: "add_header", placeholder: "Cache-Control public" },
    { name: "fastcgi_pass", placeholder: "unix:/run/php/php-fpm.sock" },
    { name: "rewrite", placeholder: "^ /index.html last" },
  ],
  upstream: [
    { name: "server", placeholder: "127.0.0.1:8080" },
    { name: "keepalive", placeholder: "32" },
    { name: "least_conn", placeholder: "" },
    { name: "ip_hash", placeholder: "" },
  ],
  if: [
    { name: "return", placeholder: "403" },
    { name: "rewrite", placeholder: "^ /index.html last" },
    { name: "set", placeholder: "$flag 1" },
  ],
};

class ParseError extends Error {
  readonly line: number;
  readonly column: number;

  constructor(message: string, line: number, column: number) {
    super(message);
    this.name = "ParseError";
    this.line = line;
    this.column = column;
  }
}

class Scanner {
  readonly src: string;
  i = 0;
  line = 1;
  column = 1;

  constructor(source: string) {
    this.src = source.startsWith("\uFEFF") ? source.slice(1) : source;
  }

  eof(): boolean {
    return this.i >= this.src.length;
  }

  peek(): string {
    return this.src[this.i] ?? "";
  }

  bump(): string {
    const ch = this.src[this.i] ?? "";
    this.i += 1;
    if (ch === "\n") {
      this.line += 1;
      this.column = 1;
    } else if (ch !== "") {
      this.column += 1;
    }
    return ch;
  }

  skipWhitespace(): void {
    while (!this.eof()) {
      const ch = this.peek();
      if (ch === " " || ch === "\t" || ch === "\r" || ch === "\n") {
        this.bump();
        continue;
      }
      break;
    }
  }

  fail(message: string): never {
    throw new ParseError(message, this.line, this.column);
  }

  readToken(): string {
    if (this.eof()) {
      this.fail("意外的文件结束");
    }
    const ch = this.peek();
    if (ch === '"' || ch === "'") {
      return this.readQuoted();
    }
    if (ch === "(") {
      return this.readParen();
    }
    return this.readWord();
  }

  private readQuoted(): string {
    const quote = this.bump();
    let out = quote;
    while (!this.eof()) {
      const ch = this.bump();
      out += ch;
      if (ch === "\\" && !this.eof()) {
        out += this.bump();
        continue;
      }
      if (ch === quote) {
        return out;
      }
    }
    this.fail("字符串没有结束引号");
  }

  private readParen(): string {
    let depth = 0;
    let out = "";
    while (!this.eof()) {
      const ch = this.peek();
      if (ch === '"' || ch === "'") {
        out += this.readQuoted();
        continue;
      }
      if (ch === "(") {
        depth += 1;
        out += this.bump();
        continue;
      }
      if (ch === ")") {
        depth -= 1;
        out += this.bump();
        if (depth === 0) {
          return out;
        }
        continue;
      }
      out += this.bump();
    }
    this.fail("括号没有闭合");
  }

  private readWord(): string {
    let out = "";
    while (!this.eof()) {
      const ch = this.peek();
      // `${name}` is a variable inside the word, not the start of a block.
      if (ch === "$" && this.src[this.i + 1] === "{") {
        const close = this.src.indexOf("}", this.i + 2);
        if (close > 0) {
          while (this.i <= close) {
            out += this.bump();
          }
          continue;
        }
      }
      // nginx only starts a comment at the start of a token; `a#b` is one word.
      if (ch === "#" && out !== "") {
        out += this.bump();
        continue;
      }
      if (
        ch === " " ||
        ch === "\t" ||
        ch === "\r" ||
        ch === "\n" ||
        ch === "{" ||
        ch === "}" ||
        ch === ";" ||
        ch === "#"
      ) {
        break;
      }
      out += this.bump();
    }
    if (out === "") {
      this.fail("预期指令名或参数");
    }
    return out;
  }
}

function parseComment(scanner: Scanner): NginxNode {
  scanner.bump();
  let text = "";
  while (!scanner.eof() && scanner.peek() !== "\n") {
    text += scanner.bump();
  }
  if (text.startsWith(" ")) {
    text = text.slice(1);
  }
  return { kind: "comment", text };
}

function parseStatement(scanner: Scanner): NginxNode {
  const name = scanner.readToken();
  const args: string[] = [];
  for (;;) {
    scanner.skipWhitespace();
    if (scanner.eof()) {
      scanner.fail(`指令「${name}」缺少分号`);
    }
    const ch = scanner.peek();
    if (ch === ";") {
      scanner.bump();
      return { kind: "directive", name, args };
    }
    if (ch === "{") {
      scanner.bump();
      const children = parseItems(scanner, true);
      scanner.skipWhitespace();
      if (scanner.peek() !== "}") {
        scanner.fail("块没有对应的 }");
      }
      scanner.bump();
      return { kind: "block", name, args, children };
    }
    if (ch === "}") {
      scanner.fail(`指令「${name}」缺少分号`);
    }
    if (ch === "#") {
      scanner.fail(`指令「${name}」在分号前出现了注释`);
    }
    args.push(scanner.readToken());
  }
}

function parseItems(scanner: Scanner, endAtBrace: boolean): NginxNode[] {
  const items: NginxNode[] = [];
  for (;;) {
    scanner.skipWhitespace();
    if (scanner.eof()) {
      if (endAtBrace) {
        scanner.fail("块没有对应的 }");
      }
      return items;
    }
    if (scanner.peek() === "}") {
      if (!endAtBrace) {
        scanner.fail("意外的 }");
      }
      return items;
    }
    if (scanner.peek() === "#") {
      items.push(parseComment(scanner));
      continue;
    }
    items.push(parseStatement(scanner));
  }
}

/** 把 nginx 配置文本解析成 AST。 */
export function parseNginx(source: string): NginxParseResult {
  try {
    const scanner = new Scanner(source);
    const children = parseItems(scanner, false);
    scanner.skipWhitespace();
    if (!scanner.eof()) {
      scanner.fail("文件末尾有无法解析的内容");
    }
    return { ok: true, document: { children } };
  } catch (caught) {
    if (caught instanceof ParseError) {
      return {
        ok: false,
        message: caught.message,
        line: caught.line,
        column: caught.column,
      };
    }
    throw caught;
  }
}

export function formatNginxHead(name: string, args: string[]): string {
  return args.length === 0 ? name : `${name} ${args.join(" ")}`;
}

export function formatNginxArgs(args: string[]): string {
  return args.join(" ");
}

/** 把可视化表单里的参数栏拆回参数数组（保留引号与括号）。 */
export function parseNginxArgs(text: string): string[] {
  const scanner = new Scanner(text);
  const args: string[] = [];
  scanner.skipWhitespace();
  while (!scanner.eof()) {
    const ch = scanner.peek();
    if (ch === ";" || ch === "{" || ch === "}") {
      scanner.bump();
      scanner.skipWhitespace();
      continue;
    }
    args.push(scanner.readToken());
    scanner.skipWhitespace();
  }
  return args;
}

function serializeNodes(nodes: NginxNode[], indent: number): string[] {
  const pad = "    ".repeat(indent);
  const lines: string[] = [];
  for (const node of nodes) {
    if (node.kind === "comment") {
      lines.push(node.text === "" ? `${pad}#` : `${pad}# ${node.text}`);
      continue;
    }
    if (node.kind === "directive") {
      lines.push(`${pad}${formatNginxHead(node.name, node.args)};`);
      continue;
    }
    lines.push(`${pad}${formatNginxHead(node.name, node.args)} {`);
    if (node.children.length === 0) {
      lines.push(`${pad}}`);
      continue;
    }
    lines.push(...serializeNodes(node.children, indent + 1));
    lines.push(`${pad}}`);
  }
  return lines;
}

/** 按 4 空格缩进写回配置文本，非空文件以换行结尾。 */
export function serializeNginx(document: NginxDocument): string {
  const lines = serializeNodes(document.children, 0);
  if (lines.length === 0) {
    return "";
  }
  return `${lines.join("\n")}\n`;
}

export function nginxBlockLabel(node: NginxNode): string {
  if (node.kind === "comment") {
    return node.text === "" ? "#" : `# ${node.text}`;
  }
  if (node.kind === "directive") {
    return formatNginxHead(node.name, node.args);
  }
  if (node.name === "server") {
    const serverName = node.children.find(
      (child) => child.kind === "directive" && child.name === "server_name",
    );
    if (serverName !== undefined && serverName.kind === "directive" && serverName.args.length > 0) {
      return `server ${serverName.args.join(" ")}`;
    }
    const listen = node.children.find(
      (child) => child.kind === "directive" && child.name === "listen",
    );
    if (listen !== undefined && listen.kind === "directive" && listen.args.length > 0) {
      return `server ${listen.args.join(" ")}`;
    }
  }
  return formatNginxHead(node.name, node.args);
}

export function nginxOutline(nodes: NginxNode[], prefix: number[] = [], depth = 0): NginxOutlineItem[] {
  const items: NginxOutlineItem[] = [];
  nodes.forEach((node, index) => {
    if (node.kind !== "block") {
      return;
    }
    const path = [...prefix, index];
    items.push({ path, depth, label: nginxBlockLabel(node), kind: "block" });
    items.push(...nginxOutline(node.children, path, depth + 1));
  });
  return items;
}

export function nginxNodeAt(nodes: NginxNode[], path: number[]): NginxNode | null {
  let list = nodes;
  let node: NginxNode | undefined;
  for (let offset = 0; offset < path.length; offset += 1) {
    const index = path[offset];
    if (index === undefined) {
      return null;
    }
    node = list[index];
    if (node === undefined) {
      return null;
    }
    if (offset === path.length - 1) {
      return node;
    }
    if (node.kind !== "block") {
      return null;
    }
    list = node.children;
  }
  return null;
}

export function nginxChildren(document: NginxDocument, path: number[]): NginxNode[] | null {
  if (path.length === 0) {
    return document.children;
  }
  const node = nginxNodeAt(document.children, path);
  if (node === null || node.kind !== "block") {
    return null;
  }
  return node.children;
}

export function nginxParentName(document: NginxDocument, path: number[]): string | null {
  if (path.length === 0) {
    return null;
  }
  const node = nginxNodeAt(document.children, path);
  return node !== null && node.kind === "block" ? node.name : null;
}

function mapBlock(
  nodes: NginxNode[],
  path: number[],
  mapper: (block: Extract<NginxNode, { kind: "block" }>) => Extract<NginxNode, { kind: "block" }>,
): NginxNode[] {
  const head = path[0];
  if (head === undefined) {
    return nodes;
  }
  const node = nodes[head];
  if (node === undefined || node.kind !== "block") {
    return nodes;
  }
  const rest = path.slice(1);
  const next = rest.length === 0 ? mapper(node) : { ...node, children: mapBlock(node.children, rest, mapper) };
  const copy = [...nodes];
  copy[head] = next;
  return copy;
}

export function replaceNginxNode(
  document: NginxDocument,
  path: number[],
  next: NginxNode,
): NginxDocument {
  if (path.length === 0) {
    return document;
  }
  const parentPath = path.slice(0, -1);
  const index = path[path.length - 1];
  if (index === undefined) {
    return document;
  }
  if (parentPath.length === 0) {
    const children = [...document.children];
    children[index] = next;
    return { children };
  }
  return {
    children: mapBlock(document.children, parentPath, (block) => {
      const children = [...block.children];
      children[index] = next;
      return { ...block, children };
    }),
  };
}

export function removeNginxNode(document: NginxDocument, path: number[]): NginxDocument {
  if (path.length === 0) {
    return document;
  }
  const parentPath = path.slice(0, -1);
  const index = path[path.length - 1];
  if (index === undefined) {
    return document;
  }
  if (parentPath.length === 0) {
    return { children: document.children.filter((_, offset) => offset !== index) };
  }
  return {
    children: mapBlock(document.children, parentPath, (block) => ({
      ...block,
      children: block.children.filter((_, offset) => offset !== index),
    })),
  };
}

export function insertNginxChild(
  document: NginxDocument,
  parentPath: number[],
  node: NginxNode,
  index?: number,
): NginxDocument {
  if (parentPath.length === 0) {
    const children = [...document.children];
    const at = index ?? children.length;
    children.splice(at, 0, node);
    return { children };
  }
  return {
    children: mapBlock(document.children, parentPath, (block) => {
      const children = [...block.children];
      const at = index ?? children.length;
      children.splice(at, 0, node);
      return { ...block, children };
    }),
  };
}

/**
 * 打开文件时的默认选中块：根上只有一个块、没有其它指令时直接进入该块，
 * 这样双击一段 `server { ... }` 就能看到 listen / server_name。
 */
export function defaultNginxPath(document: NginxDocument): number[] {
  const significant = document.children.filter((node) => node.kind !== "comment");
  const only = significant[0];
  if (significant.length !== 1 || only === undefined || only.kind !== "block") {
    return [];
  }
  const index = document.children.indexOf(only);
  return index >= 0 ? [index] : [];
}

export function nginxDirectiveHints(blockName: string | null): NginxDirectiveHint[] {
  return DIRECTIVE_HINTS[blockName ?? ""] ?? DIRECTIVE_HINTS[""] ?? [];
}

export function nginxBlockHints(parentName: string | null): NginxBlockHint[] {
  switch (parentName) {
    case null:
      return [
        { id: "events", label: "events", name: "events" },
        { id: "http", label: "http", name: "http" },
        { id: "server", label: "server", name: "server" },
        { id: "stream", label: "stream", name: "stream" },
      ];
    case "http":
      return [
        { id: "server", label: "server", name: "server" },
        { id: "upstream", label: "upstream", name: "upstream" },
        { id: "map", label: "map", name: "map" },
        { id: "types", label: "types", name: "types" },
      ];
    case "server":
      return [
        { id: "location", label: "location", name: "location" },
        { id: "proxy-location", label: "反向代理 location", name: "location" },
        { id: "if", label: "if", name: "if" },
      ];
    case "location":
      return [
        { id: "location", label: "嵌套 location", name: "location" },
        { id: "proxy-location", label: "反向代理 location", name: "location" },
        { id: "if", label: "if", name: "if" },
        { id: "limit_except", label: "limit_except", name: "limit_except" },
      ];
    case "events":
    case "upstream":
      return [];
    default:
      return [
        { id: "location", label: "location", name: "location" },
        { id: "if", label: "if", name: "if" },
      ];
  }
}

export function nginxTemplate(id: string): NginxNode {
  switch (id) {
    case "events":
      return {
        kind: "block",
        name: "events",
        args: [],
        children: [{ kind: "directive", name: "worker_connections", args: ["1024"] }],
      };
    case "http":
      return {
        kind: "block",
        name: "http",
        args: [],
        children: [
          { kind: "directive", name: "include", args: ["mime.types"] },
          { kind: "directive", name: "sendfile", args: ["on"] },
          { kind: "directive", name: "keepalive_timeout", args: ["65"] },
        ],
      };
    case "server":
      return {
        kind: "block",
        name: "server",
        args: [],
        children: [
          { kind: "directive", name: "listen", args: ["80"] },
          { kind: "directive", name: "server_name", args: ["_"] },
          {
            kind: "block",
            name: "location",
            args: ["/"],
            children: [
              { kind: "directive", name: "root", args: ["/usr/share/nginx/html"] },
              { kind: "directive", name: "index", args: ["index.html"] },
            ],
          },
        ],
      };
    case "location":
      return {
        kind: "block",
        name: "location",
        args: ["/"],
        children: [{ kind: "directive", name: "root", args: ["/usr/share/nginx/html"] }],
      };
    case "proxy-location":
      return {
        kind: "block",
        name: "location",
        args: ["/api"],
        children: [
          { kind: "directive", name: "proxy_pass", args: ["http://backend"] },
          { kind: "directive", name: "proxy_set_header", args: ["Host", "$host"] },
          { kind: "directive", name: "proxy_set_header", args: ["X-Real-IP", "$remote_addr"] },
        ],
      };
    case "upstream":
      return {
        kind: "block",
        name: "upstream",
        args: ["backend"],
        children: [{ kind: "directive", name: "server", args: ["127.0.0.1:8080"] }],
      };
    case "if":
      return {
        kind: "block",
        name: "if",
        args: ["($request_method = POST)"],
        children: [{ kind: "directive", name: "return", args: ["405"] }],
      };
    case "map":
      return {
        kind: "block",
        name: "map",
        args: ["$http_upgrade", "$connection_upgrade"],
        children: [
          { kind: "directive", name: "default", args: ["upgrade"] },
          { kind: "directive", name: "''", args: ["close"] },
        ],
      };
    case "types":
      return {
        kind: "block",
        name: "types",
        args: [],
        children: [{ kind: "directive", name: "text/html", args: ["html"] }],
      };
    case "stream":
      return { kind: "block", name: "stream", args: [], children: [] };
    case "limit_except":
      return {
        kind: "block",
        name: "limit_except",
        args: ["GET"],
        children: [{ kind: "directive", name: "deny", args: ["all"] }],
      };
    default:
      return { kind: "block", name: id, args: [], children: [] };
  }
}
