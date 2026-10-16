/**
 * 按已识别的语言美化文本。解析类格式（JSON/YAML/Nginx/INI）走 AST 再序列化；
 * 标记与样式类格式做缩进重排。解析失败返回错误，不改原文。
 */

import { languageLabel, type EditorLanguage } from "./editorLanguage";
import { iniStyleOf, parseIni, serializeIni } from "./iniConfig";
import { parseStructured, serializeStructured } from "./jsonTree";
import { formatMarkup } from "./formatMarkup";
import { parseNginx, serializeNginx } from "./nginxConfig";

export type FormatResult = { ok: true; text: string } | { ok: false; message: string };

const SQL_BREAK = new Set([
  "select",
  "from",
  "where",
  "join",
  "group",
  "order",
  "having",
  "limit",
  "offset",
  "union",
  "insert",
  "update",
  "delete",
  "set",
  "values",
  "create",
  "alter",
  "drop",
]);

const SQL_UPPER = new Set([
  ...SQL_BREAK,
  "and",
  "or",
  "on",
  "as",
  "by",
  "into",
  "not",
  "null",
  "is",
  "in",
  "like",
  "between",
  "exists",
  "case",
  "when",
  "then",
  "else",
  "end",
  "distinct",
  "all",
  "outer",
  "left",
  "right",
  "inner",
  "full",
  "join",
]);

export function supportsFormat(language: EditorLanguage): boolean {
  switch (language) {
    case "json":
    case "yaml":
    case "nginx":
    case "ini":
    case "xml":
    case "html":
    case "css":
    case "sql":
      return true;
    default:
      return false;
  }
}

function withNewline(text: string): string {
  if (text === "") {
    return "";
  }
  return text.endsWith("\n") ? text : `${text}\n`;
}

function formatCss(source: string): string {
  let output = "";
  let indent = 0;
  let index = 0;
  let atLineStart = true;
  let needSpace = false;
  let parenDepth = 0;
  const n = source.length;

  /** True when the colon at `from` sits in a selector (`a:hover {`), not a declaration. */
  const inSelector = (from: number): boolean => {
    for (let cursor = from + 1; cursor < n; cursor += 1) {
      const next = source[cursor];
      if (next === "{") {
        return true;
      }
      if (next === ";" || next === "}") {
        return false;
      }
    }
    return indent === 0;
  };

  const pad = (): string => "    ".repeat(indent);

  const write = (chunk: string, spaceBefore: boolean): void => {
    if (chunk === "") {
      return;
    }
    if (atLineStart && !chunk.startsWith("\n")) {
      output += pad();
      atLineStart = false;
      needSpace = false;
    } else if (spaceBefore && needSpace && !output.endsWith(" ") && !output.endsWith("\n")) {
      output += " ";
    }
    needSpace = false;
    output += chunk;
    atLineStart = chunk.endsWith("\n");
  };

  while (index < n) {
    const ch = source[index] ?? "";
    if (ch === "/" && source[index + 1] === "*") {
      const end = source.indexOf("*/", index + 2);
      const comment = end < 0 ? source.slice(index) : source.slice(index, end + 2);
      write(comment.trim(), true);
      write("\n", false);
      index = end < 0 ? n : end + 2;
      continue;
    }
    if (ch === '"' || ch === "'") {
      const start = index;
      index += 1;
      while (index < n) {
        if (source[index] === "\\") {
          index += 2;
          continue;
        }
        if (source[index] === ch) {
          index += 1;
          break;
        }
        index += 1;
      }
      write(source.slice(start, index), true);
      continue;
    }
    if (ch === " " || ch === "\t" || ch === "\n" || ch === "\r") {
      if (!atLineStart) {
        needSpace = true;
      }
      index += 1;
      continue;
    }
    if (ch === "{") {
      if (!atLineStart && !output.endsWith(" ")) {
        output += " ";
      }
      write("{\n", false);
      indent += 1;
      index += 1;
      continue;
    }
    if (ch === "}") {
      if (!atLineStart) {
        write(";\n", false);
      }
      indent = Math.max(0, indent - 1);
      atLineStart = true;
      write("}\n", false);
      index += 1;
      continue;
    }
    if (ch === ";") {
      write(";\n", false);
      index += 1;
      continue;
    }
    if (ch === ":") {
      const double = source[index + 1] === ":";
      // Spacing a pseudo-class or a url(http://…) would change what it means.
      const raw = double || parenDepth > 0 || inSelector(index);
      write(double ? "::" : raw ? ":" : ": ", false);
      index += double ? 2 : 1;
      continue;
    }
    if (ch === ",") {
      write(", ", false);
      index += 1;
      continue;
    }
    if (ch === "(") {
      parenDepth += 1;
    } else if (ch === ")") {
      parenDepth = Math.max(0, parenDepth - 1);
    }
    write(ch, true);
    index += 1;
  }

  return withNewline(output.trim());
}

type SqlTok = { kind: "word" | "string" | "punct" | "comment"; value: string };

function tokenizeSql(source: string): SqlTok[] {
  const tokens: SqlTok[] = [];
  let index = 0;
  const n = source.length;
  while (index < n) {
    const ch = source[index] ?? "";
    if (ch === " " || ch === "\t" || ch === "\n" || ch === "\r") {
      index += 1;
      continue;
    }
    if (ch === "-" && source[index + 1] === "-") {
      const end = source.indexOf("\n", index);
      const stop = end < 0 ? n : end;
      tokens.push({ kind: "comment", value: source.slice(index, stop).trim() });
      index = stop;
      continue;
    }
    if (ch === "/" && source[index + 1] === "*") {
      const end = source.indexOf("*/", index + 2);
      const stop = end < 0 ? n : end + 2;
      tokens.push({ kind: "comment", value: source.slice(index, stop).trim() });
      index = stop;
      continue;
    }
    if (ch === "'" || ch === '"' || ch === "`") {
      const start = index;
      index += 1;
      while (index < n) {
        if (source[index] === ch && source[index + 1] === ch) {
          index += 2;
          continue;
        }
        if (source[index] === ch) {
          index += 1;
          break;
        }
        index += 1;
      }
      tokens.push({ kind: "string", value: source.slice(start, index) });
      continue;
    }
    if (/[A-Za-z0-9_]/.test(ch)) {
      const start = index;
      index += 1;
      while (index < n && /[A-Za-z0-9_]/.test(source[index] ?? "")) {
        index += 1;
      }
      tokens.push({ kind: "word", value: source.slice(start, index) });
      continue;
    }
    tokens.push({ kind: "punct", value: ch });
    index += 1;
  }
  return tokens;
}

function formatSql(source: string): string {
  const tokens = tokenizeSql(source);
  const lines: string[] = [];
  let current = "";
  let indent = 0;

  const flush = (): void => {
    const trimmed = current.trim();
    if (trimmed !== "") {
      lines.push(`${"    ".repeat(indent)}${trimmed}`);
    }
    current = "";
  };

  const append = (chunk: string): void => {
    current = current.trim() === "" ? chunk : `${current} ${chunk}`;
  };

  for (const token of tokens) {
    if (token.kind === "comment") {
      flush();
      indent = 0;
      lines.push(token.value);
      continue;
    }
    if (token.kind === "word") {
      const lower = token.value.toLowerCase();
      const display = SQL_UPPER.has(lower) ? lower.toUpperCase() : token.value;
      const breaks = SQL_BREAK.has(lower) || lower === "and" || lower === "or";
      if (breaks && current.trim() !== "") {
        flush();
      }
      if (lower === "and" || lower === "or") {
        indent = 1;
      } else if (breaks) {
        indent = 0;
      }
      append(display);
      continue;
    }
    if (token.kind === "string") {
      append(token.value);
      continue;
    }
    if (token.value === ",") {
      current = `${current.trimEnd()},`;
      continue;
    }
    if (token.value === "(") {
      current = `${current.trimEnd()} (`;
      continue;
    }
    if (token.value === ")") {
      current = `${current.trimEnd()})`;
      continue;
    }
    if (token.value === ";") {
      current = `${current.trimEnd()};`;
      flush();
      indent = 0;
      continue;
    }
    if (token.value === "=") {
      current = `${current.trimEnd()} =`;
      continue;
    }
    current = `${current.trimEnd()}${token.value}`;
  }
  flush();
  return withNewline(lines.join("\n"));
}

/** 按语言美化；不支持或解析失败时 ok 为 false，原文应保持不动。 */
export function formatDocument(source: string, language: EditorLanguage, fileName = ""): FormatResult {
  if (!supportsFormat(language)) {
    return { ok: false, message: `${languageLabel(language)} 暂不支持自动格式化` };
  }
  if (source.trim() === "") {
    return { ok: true, text: source };
  }

  switch (language) {
    case "json": {
      const parsed = parseStructured(source, "json");
      if (!parsed.ok) {
        return { ok: false, message: parsed.message };
      }
      return { ok: true, text: serializeStructured(parsed.value, "json") };
    }
    case "yaml": {
      const parsed = parseStructured(source, "yaml");
      if (!parsed.ok) {
        return { ok: false, message: parsed.message };
      }
      return { ok: true, text: serializeStructured(parsed.value, "yaml") };
    }
    case "nginx": {
      const parsed = parseNginx(source);
      if (!parsed.ok) {
        return { ok: false, message: `第 ${parsed.line} 行：${parsed.message}` };
      }
      return { ok: true, text: serializeNginx(parsed.document) };
    }
    case "ini": {
      const parsed = parseIni(source);
      if (!parsed.ok) {
        return { ok: false, message: parsed.message };
      }
      return { ok: true, text: serializeIni(parsed.document, iniStyleOf(fileName)) };
    }
    case "xml":
      return { ok: true, text: formatMarkup(source, "xml") };
    case "html":
      return { ok: true, text: formatMarkup(source, "html") };
    case "css":
      return { ok: true, text: formatCss(source) };
    case "sql":
      return { ok: true, text: formatSql(source) };
    default:
      return { ok: false, message: `${languageLabel(language)} 暂不支持自动格式化` };
  }
}
