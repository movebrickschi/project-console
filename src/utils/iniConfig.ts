/**
 * .ini / .env / .properties 的行级解析。
 *
 * 可视化表按节和键值对编辑；写回时 `.env` 用 `KEY=value`，ini 用 `key = value`。
 * 注释会保留，空行会收掉。
 */

export type IniLeaf =
  | { kind: "comment"; text: string }
  | {
      kind: "pair";
      key: string;
      value: string;
      /** Quote the value had in the file, so a visual save writes it back the same way. */
      quote?: '"' | "'";
    };

export type IniNode = IniLeaf | { kind: "section"; name: string; children: IniLeaf[] };

export interface IniDocument {
  children: IniNode[];
}

export type IniStyle = "ini" | "env";

export interface IniParseOk {
  ok: true;
  document: IniDocument;
}

export interface IniParseErr {
  ok: false;
  message: string;
  line: number;
}

export type IniParseResult = IniParseOk | IniParseErr;

export function iniStyleOf(fileName: string): IniStyle {
  const name = fileName.replace(/\\/g, "/").split("/").at(-1)?.toLowerCase() ?? "";
  if (name === ".env" || name.startsWith(".env.") || name.endsWith(".env")) {
    return "env";
  }
  return "ini";
}

function unquote(raw: string): { value: string; quote?: '"' | "'" } {
  if (raw.length >= 2) {
    const start = raw[0];
    const end = raw[raw.length - 1];
    if (start === "'" && end === "'") {
      // Single quotes are literal in .env and shell; unescaping here changed
      // `'C:\\x'` into `C:\x` on the next save.
      return { value: raw.slice(1, -1), quote: "'" };
    }
    if (start === '"' && end === '"') {
      return {
        value: raw.slice(1, -1).replace(/\\(["\\])/g, "$1"),
        quote: '"',
      };
    }
  }
  return { value: raw };
}

function doubleQuote(value: string): string {
  return `"${value.replace(/\\/g, "\\\\").replace(/"/g, '\\"')}"`;
}

/**
 * Plain ini / .properties / systemd files treat quotes as part of the value,
 * so they are only added there when the value could not survive without them
 * (edge whitespace or a leading quote). .env follows shell rules.
 */
function quoteValue(value: string, style: IniStyle, quote?: '"' | "'"): string {
  if (quote === "'" && !value.includes("'")) {
    return `'${value}'`;
  }
  if (quote !== undefined) {
    return doubleQuote(value);
  }
  if (value === "") {
    return "";
  }
  const needs = style === "env" ? /[\s#'"\\]/.test(value) : /^\s|\s$|^["']/.test(value);
  return needs ? doubleQuote(value) : value;
}

function parseLeaf(line: string, lineNumber: number): IniLeaf | { kind: "blank" } | IniParseErr {
  const trimmed = line.trim();
  if (trimmed === "") {
    return { kind: "blank" };
  }
  if (trimmed.startsWith("#") || trimmed.startsWith(";")) {
    const text = trimmed.slice(1).startsWith(" ") ? trimmed.slice(2) : trimmed.slice(1);
    return { kind: "comment", text };
  }
  const eq = line.indexOf("=");
  if (eq < 0) {
    return { ok: false, message: `第 ${lineNumber} 行缺少 =`, line: lineNumber };
  }
  let key = line.slice(0, eq).trim();
  if (key.startsWith("export ")) {
    key = key.slice(7).trim();
  }
  if (key === "") {
    return { ok: false, message: `第 ${lineNumber} 行键名为空`, line: lineNumber };
  }
  const parsed = unquote(line.slice(eq + 1).trim());
  return parsed.quote === undefined
    ? { kind: "pair", key, value: parsed.value }
    : { kind: "pair", key, value: parsed.value, quote: parsed.quote };
}

export function parseIni(source: string): IniParseResult {
  const children: IniNode[] = [];
  let current: Extract<IniNode, { kind: "section" }> | null = null;
  const lines = source.replace(/\r\n/g, "\n").split("\n");
  for (let index = 0; index < lines.length; index += 1) {
    const line = lines[index] ?? "";
    const lineNumber = index + 1;
    const trimmed = line.trim();
    if (trimmed.startsWith("[") && trimmed.endsWith("]") && trimmed.length >= 2) {
      current = { kind: "section", name: trimmed.slice(1, -1).trim(), children: [] };
      children.push(current);
      continue;
    }
    const leaf = parseLeaf(line, lineNumber);
    if ("ok" in leaf) {
      return leaf;
    }
    if (leaf.kind === "blank") {
      continue;
    }
    if (current !== null) {
      current.children.push(leaf);
    } else {
      children.push(leaf);
    }
  }
  return { ok: true, document: { children } };
}

function serializeLeaf(node: IniLeaf, style: IniStyle): string {
  if (node.kind === "comment") {
    return node.text === "" ? "#" : `# ${node.text}`;
  }
  const value = quoteValue(node.value, style, node.quote);
  return style === "env" ? `${node.key}=${value}` : `${node.key} = ${value}`;
}

export function serializeIni(document: IniDocument, style: IniStyle): string {
  const lines: string[] = [];
  for (const node of document.children) {
    if (node.kind === "section") {
      if (lines.length > 0) {
        lines.push("");
      }
      lines.push(`[${node.name}]`);
      for (const child of node.children) {
        lines.push(serializeLeaf(child, style));
      }
      continue;
    }
    lines.push(serializeLeaf(node, style));
  }
  if (lines.length === 0) {
    return "";
  }
  return `${lines.join("\n")}\n`;
}

export function replaceIniNode(document: IniDocument, path: number[], next: IniNode): IniDocument {
  const [head, tail] = path;
  if (head === undefined) {
    return document;
  }
  if (tail === undefined) {
    const children = [...document.children];
    children[head] = next;
    return { children };
  }
  const section = document.children[head];
  if (section === undefined || section.kind !== "section") {
    return document;
  }
  const children = [...section.children];
  if (next.kind === "section") {
    return document;
  }
  children[tail] = next;
  const copy = [...document.children];
  copy[head] = { ...section, children };
  return { children: copy };
}

export function removeIniNode(document: IniDocument, path: number[]): IniDocument {
  const [head, tail] = path;
  if (head === undefined) {
    return document;
  }
  if (tail === undefined) {
    return { children: document.children.filter((_, index) => index !== head) };
  }
  const section = document.children[head];
  if (section === undefined || section.kind !== "section") {
    return document;
  }
  const copy = [...document.children];
  copy[head] = { ...section, children: section.children.filter((_, index) => index !== tail) };
  return { children: copy };
}

export function insertIniChild(document: IniDocument, parentPath: number[], node: IniNode): IniDocument {
  if (parentPath.length === 0) {
    return { children: [...document.children, node] };
  }
  const head = parentPath[0];
  if (head === undefined) {
    return document;
  }
  const section = document.children[head];
  if (section === undefined || section.kind !== "section" || node.kind === "section") {
    return document;
  }
  const copy = [...document.children];
  copy[head] = { ...section, children: [...section.children, node] };
  return { children: copy };
}
