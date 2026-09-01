/**
 * JSON / YAML 共用的树操作。可视化编辑把内容当成值树改，再按原语法写回。
 * YAML 走 `yaml` 包；注释与锚点在可视化保存时不会保留。
 */

import { parse as parseYamlDocument, stringify as stringifyYaml } from "yaml";

export type StructuredSyntax = "json" | "yaml";

export type JsonType = "string" | "number" | "boolean" | "null" | "object" | "array";

export type StructuredParseResult =
  | { ok: true; value: unknown }
  | { ok: false; message: string };

export type JsonPath = Array<string | number>;

export function isJsonObject(value: unknown): value is Record<string, unknown> {
  return value !== null && typeof value === "object" && !Array.isArray(value);
}

export function jsonTypeOf(value: unknown): JsonType {
  if (value === null) {
    return "null";
  }
  if (Array.isArray(value)) {
    return "array";
  }
  switch (typeof value) {
    case "string":
      return "string";
    case "number":
      return "number";
    case "boolean":
      return "boolean";
    case "object":
      return "object";
    default:
      return "string";
  }
}

export function defaultJsonValue(type: JsonType): unknown {
  switch (type) {
    case "string":
      return "";
    case "number":
      return 0;
    case "boolean":
      return false;
    case "null":
      return null;
    case "object":
      return {};
    case "array":
      return [];
  }
}

export function jsonTypeLabel(type: JsonType): string {
  switch (type) {
    case "string":
      return "字符串";
    case "number":
      return "数字";
    case "boolean":
      return "布尔";
    case "null":
      return "空";
    case "object":
      return "对象";
    case "array":
      return "数组";
  }
}

export function parseStructured(source: string, syntax: StructuredSyntax): StructuredParseResult {
  const trimmed = source.trim();
  if (trimmed === "") {
    return { ok: true, value: {} };
  }
  if (syntax === "json") {
    try {
      return { ok: true, value: JSON.parse(source) as unknown };
    } catch (caught) {
      return {
        ok: false,
        message: caught instanceof Error ? caught.message : "JSON 无效",
      };
    }
  }
  try {
    const value = parseYamlDocument(source) as unknown;
    return { ok: true, value: value === undefined ? {} : value };
  } catch (caught) {
    return {
      ok: false,
      message: caught instanceof Error ? caught.message : "YAML 无效",
    };
  }
}

export function serializeStructured(value: unknown, syntax: StructuredSyntax): string {
  if (syntax === "json") {
    return `${JSON.stringify(value, null, 2)}\n`;
  }
  const text = stringifyYaml(value, { indent: 2, lineWidth: 0 });
  return text.endsWith("\n") ? text : `${text}\n`;
}

export function uniqueObjectKey(record: Record<string, unknown>, base = "key"): string {
  if (!(base in record)) {
    return base;
  }
  let index = 1;
  while (`${base}${index}` in record) {
    index += 1;
  }
  return `${base}${index}`;
}

function cloneRoot(root: unknown): unknown {
  if (Array.isArray(root)) {
    return [...root];
  }
  if (isJsonObject(root)) {
    return { ...root };
  }
  return root;
}

export function jsonGetAt(root: unknown, path: JsonPath): unknown {
  let current = root;
  for (const segment of path) {
    if (Array.isArray(current) && typeof segment === "number") {
      current = current[segment];
      continue;
    }
    if (isJsonObject(current) && typeof segment === "string") {
      current = current[segment];
      continue;
    }
    return undefined;
  }
  return current;
}

export function jsonSetAt(root: unknown, path: JsonPath, value: unknown): unknown {
  if (path.length === 0) {
    return value;
  }
  const head = path[0];
  const rest = path.slice(1);
  if (Array.isArray(root) && typeof head === "number") {
    const copy = [...root];
    const current = copy[head];
    copy[head] = rest.length === 0 ? value : jsonSetAt(current, rest, value);
    return copy;
  }
  if (isJsonObject(root) && typeof head === "string") {
    const copy = { ...root };
    copy[head] = rest.length === 0 ? value : jsonSetAt(copy[head], rest, value);
    return copy;
  }
  return cloneRoot(root);
}

export function jsonDeleteAt(root: unknown, path: JsonPath): unknown {
  if (path.length === 0) {
    return root;
  }
  const head = path[0];
  const rest = path.slice(1);
  if (rest.length === 0) {
    if (Array.isArray(root) && typeof head === "number") {
      return root.filter((_, index) => index !== head);
    }
    if (isJsonObject(root) && typeof head === "string") {
      const copy = { ...root };
      delete copy[head];
      return copy;
    }
    return root;
  }
  if (Array.isArray(root) && typeof head === "number") {
    const copy = [...root];
    copy[head] = jsonDeleteAt(copy[head], rest);
    return copy;
  }
  if (isJsonObject(root) && typeof head === "string") {
    const copy = { ...root };
    copy[head] = jsonDeleteAt(copy[head], rest);
    return copy;
  }
  return root;
}

export function jsonRenameKey(root: unknown, path: JsonPath, from: string, to: string): unknown {
  const trimmed = to.trim();
  if (trimmed === "" || trimmed === from) {
    return root;
  }
  const parent = jsonGetAt(root, path);
  if (!isJsonObject(parent) || trimmed in parent) {
    return root;
  }
  const renamed: Record<string, unknown> = {};
  for (const [key, value] of Object.entries(parent)) {
    renamed[key === from ? trimmed : key] = value;
  }
  return jsonSetAt(root, path, renamed);
}

export function jsonInsertChild(root: unknown, path: JsonPath, value: unknown, key?: string): unknown {
  const parent = jsonGetAt(root, path);
  if (Array.isArray(parent)) {
    return jsonSetAt(root, path, [...parent, value]);
  }
  if (isJsonObject(parent)) {
    const nextKey = uniqueObjectKey(parent, key ?? "key");
    return jsonSetAt(root, path, { ...parent, [nextKey]: value });
  }
  return root;
}
