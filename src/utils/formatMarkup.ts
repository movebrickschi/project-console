/**
 * XML / HTML 缩进美化。标签内部的属性原文保留，只调整层级与空白。
 * HTML 会识别空元素（img/br/…）和 pre/script/style/textarea 的原文块。
 */

export type MarkupKind = "xml" | "html";

type MarkupToken =
  | { kind: "text"; value: string }
  | { kind: "comment"; value: string }
  | { kind: "cdata"; value: string }
  | { kind: "doctype"; value: string }
  | { kind: "pi"; value: string }
  | { kind: "open"; name: string; raw: string; selfClosing: boolean }
  | { kind: "close"; name: string; raw: string }
  | { kind: "raw"; value: string };

const VOID_HTML = new Set([
  "area",
  "base",
  "br",
  "col",
  "embed",
  "hr",
  "img",
  "input",
  "link",
  "meta",
  "param",
  "source",
  "track",
  "wbr",
]);

const RAW_HTML = new Set(["pre", "script", "style", "textarea"]);

function isNameChar(ch: string): boolean {
  return /[A-Za-z0-9_:-]/.test(ch);
}

function readQuoted(source: string, start: number, quote: string): number {
  let index = start + 1;
  while (index < source.length) {
    const ch = source[index];
    if (ch === "\\") {
      index += 2;
      continue;
    }
    if (ch === quote) {
      return index + 1;
    }
    index += 1;
  }
  return source.length;
}

function readUntil(source: string, start: number, end: string): number {
  const found = source.indexOf(end, start);
  return found < 0 ? source.length : found + end.length;
}

function tagName(raw: string): string {
  const match = /^<\/?\s*([A-Za-z_:][\w:.-]*)/.exec(raw);
  return match?.[1] ?? "";
}

function tokenizeMarkup(source: string, html: boolean): MarkupToken[] {
  const tokens: MarkupToken[] = [];
  let index = 0;
  let rawUntil: string | null = null;

  while (index < source.length) {
    if (rawUntil !== null) {
      const close = `</${rawUntil}`;
      const found = source.toLowerCase().indexOf(close.toLowerCase(), index);
      const end = found < 0 ? source.length : found;
      if (end > index) {
        tokens.push({ kind: "raw", value: source.slice(index, end) });
      }
      index = end;
      rawUntil = null;
      continue;
    }

    const ch = source[index];
    if (ch !== "<") {
      const next = source.indexOf("<", index);
      const end = next < 0 ? source.length : next;
      tokens.push({ kind: "text", value: source.slice(index, end) });
      index = end;
      continue;
    }

    const rest = source.slice(index);
    if (rest.startsWith("<!--")) {
      const end = readUntil(source, index + 4, "-->");
      tokens.push({ kind: "comment", value: source.slice(index, end) });
      index = end;
      continue;
    }
    if (rest.startsWith("<![CDATA[")) {
      const end = readUntil(source, index + 9, "]]>");
      tokens.push({ kind: "cdata", value: source.slice(index, end) });
      index = end;
      continue;
    }
    if (rest.startsWith("<!DOCTYPE") || rest.startsWith("<!doctype")) {
      const end = readUntil(source, index, ">");
      tokens.push({ kind: "doctype", value: source.slice(index, end) });
      index = end;
      continue;
    }
    if (rest.startsWith("<?")) {
      const end = readUntil(source, index + 2, "?>");
      tokens.push({ kind: "pi", value: source.slice(index, end) });
      index = end;
      continue;
    }

    let cursor = index + 1;
    const closing = source[cursor] === "/";
    if (closing) {
      cursor += 1;
    }
    while (cursor < source.length && isNameChar(source[cursor] ?? "")) {
      cursor += 1;
    }
    while (cursor < source.length) {
      const current = source[cursor] ?? "";
      if (current === '"' || current === "'") {
        cursor = readQuoted(source, cursor, current);
        continue;
      }
      if (current === ">") {
        cursor += 1;
        break;
      }
      cursor += 1;
    }
    const raw = source.slice(index, cursor);
    const name = tagName(raw);
    index = cursor;
    if (closing) {
      tokens.push({ kind: "close", name, raw });
      continue;
    }
    const selfClosing = /\/\s*>$/.test(raw) || (html && VOID_HTML.has(name.toLowerCase()));
    tokens.push({ kind: "open", name, raw, selfClosing });
    if (html && !selfClosing && RAW_HTML.has(name.toLowerCase())) {
      rawUntil = name;
    }
  }
  return tokens;
}

function pad(indent: number): string {
  return "    ".repeat(indent);
}

function flushText(value: string, indent: number, html: boolean): string | null {
  const trimmed = html ? value.replace(/\s+/g, " ").trim() : value.trim();
  if (trimmed === "") {
    return null;
  }
  return `${pad(indent)}${trimmed}`;
}

/** 按层级重排 XML/HTML。无法配对的标签仍会尽量缩进，不报错。 */
export function formatMarkup(source: string, kind: MarkupKind): string {
  const html = kind === "html";
  const tokens = tokenizeMarkup(source, html);
  const lines: string[] = [];
  let indent = 0;

  for (const token of tokens) {
    switch (token.kind) {
      case "text": {
        const line = flushText(token.value, indent, html);
        if (line !== null) {
          lines.push(line);
        }
        break;
      }
      case "raw":
        if (token.value !== "") {
          lines.push(token.value.replace(/\s+$/, "").replace(/^\n/, ""));
        }
        break;
      case "comment":
      case "cdata":
      case "doctype":
      case "pi":
        lines.push(`${pad(indent)}${token.value.trim()}`);
        break;
      case "close":
        indent = Math.max(0, indent - 1);
        lines.push(`${pad(indent)}${token.raw.trim()}`);
        break;
      case "open":
        lines.push(`${pad(indent)}${token.raw.trim()}`);
        if (!token.selfClosing) {
          indent += 1;
        }
        break;
    }
  }

  if (lines.length === 0) {
    return source.trim() === "" ? "" : `${source.trim()}\n`;
  }
  return `${lines.join("\n")}\n`;
}
