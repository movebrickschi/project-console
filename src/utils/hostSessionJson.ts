/**
 * SSH session JSON used as an interchange format with other terminal clients.
 *
 * There is no single official schema. Export follows Electerm's bookmark JSON
 * (the format most widely round-tripped in the Chinese SSH-client market) and
 * fills in the field aliases FinalShell, Termius, Tabby, and OpenSSH-config
 * JSON importers look for. Import walks any JSON tree and picks up objects that
 * look like an SSH host, so a file from those tools — or a plain array of
 * `{ host, port, username }` — lands as hosts here.
 *
 * Passwords stored in this app never leave the OS credential store, so export
 * writes an empty `password`. Import still reads `password` / `passphrase`
 * when another tool included them.
 */

import type { CreateHostParams, Host, SshAuthMethod } from "../api/generated";

export const MAX_NAME_CHARS = 100;
export const MAX_ADDRESS_CHARS = 255;
export const MAX_USERNAME_CHARS = 100;
export const MAX_GROUP_CHARS = 50;
export const MAX_TAGS = 20;
export const MAX_TAG_CHARS = 50;
export const DEFAULT_SSH_PORT = 22;
export const DEFAULT_USERNAME = "root";

const NON_SSH_TYPES = new Set([
  "telnet",
  "serial",
  "rdp",
  "vnc",
  "ftp",
  "local",
  "shell",
  "cmd",
  "powershell",
  "unix",
  "linux-local",
  "ssh.local",
  "serialport",
  "local-terminal",
  "terminal",
]);

const COLLECTION_KEYS = new Set([
  "bookmarks",
  "bookmarkgroups",
  "hosts",
  "sessions",
  "items",
  "children",
  "profiles",
  "connections",
  "servers",
  "nodes",
  "list",
  "data",
  "ssh",
  "config",
  "options",
  "connection",
  "session",
  "sshoptions",
  "entries",
  "records",
  "groups",
]);

const NESTED_FLAT_KEYS = [
  "ssh",
  "options",
  "connection",
  "config",
  "session",
  "sshOptions",
  "ssh_options",
] as const;

export interface HostSessionDraft {
  name: string;
  address: string;
  port: number;
  username: string;
  authMethod: SshAuthMethod;
  privateKeyPath: string | null;
  group: string;
  tags: string[];
  secret: string | null;
}

export interface HostSessionParseResult {
  drafts: HostSessionDraft[];
  skippedNonSsh: number;
}

export interface HostImportPlan {
  toCreate: CreateHostParams[];
  skippedDuplicate: number;
}

type JsonObject = Record<string, unknown>;

function isObject(value: unknown): value is JsonObject {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function asString(value: unknown): string | null {
  if (typeof value === "string") {
    const trimmed = value.trim();
    return trimmed === "" ? null : trimmed;
  }
  if (typeof value === "number" && Number.isFinite(value)) {
    return String(value);
  }
  return null;
}

function pickString(obj: JsonObject, keys: readonly string[]): string | null {
  for (const key of keys) {
    if (Object.prototype.hasOwnProperty.call(obj, key)) {
      const value = asString(obj[key]);
      if (value !== null) {
        return value;
      }
    }
  }
  const lowered = new Map<string, unknown>();
  for (const [key, value] of Object.entries(obj)) {
    lowered.set(key.toLowerCase(), value);
  }
  for (const key of keys) {
    const value = asString(lowered.get(key.toLowerCase()));
    if (value !== null) {
      return value;
    }
  }
  return null;
}

function pickByKeyPattern(obj: JsonObject, patterns: readonly RegExp[]): string | null {
  for (const [key, value] of Object.entries(obj)) {
    if (patterns.some((pattern) => pattern.test(key))) {
      const text = asString(value);
      if (text !== null) {
        return text;
      }
    }
  }
  return null;
}

function pickPort(obj: JsonObject): number | null {
  const raw =
    pickString(obj, ["port", "sshPort", "Port", "portNumber", "ssh_port"]) ??
    pickByKeyPattern(obj, [/(^|\.)port$/i, /sshport/i]);
  if (raw === null) {
    return null;
  }
  const port = Number(raw);
  if (!Number.isInteger(port) || port < 1 || port > 65535) {
    return null;
  }
  return port;
}

function pickTags(obj: JsonObject): string[] {
  const raw = obj["tags"] ?? obj["labels"] ?? obj["tag"];
  const values: string[] = [];
  if (typeof raw === "string") {
    for (const part of raw.split(/[,;|]/)) {
      const tag = part.trim();
      if (tag !== "") {
        values.push(tag);
      }
    }
  } else if (Array.isArray(raw)) {
    for (const item of raw) {
      const tag = asString(item);
      if (tag !== null) {
        values.push(tag);
      }
    }
  }
  const unique: string[] = [];
  for (const tag of values) {
    const clipped = tag.slice(0, MAX_TAG_CHARS);
    if (!unique.some((existing) => existing.toLocaleLowerCase() === clipped.toLocaleLowerCase())) {
      unique.push(clipped);
    }
    if (unique.length >= MAX_TAGS) {
      break;
    }
  }
  return unique;
}

function parseEndpoint(raw: string): {
  address: string;
  port: number | null;
  username: string | null;
} {
  let value = raw.trim().replace(/^ssh:\/\//i, "");
  let username: string | null = null;
  const at = value.lastIndexOf("@");
  if (at > 0) {
    username = value.slice(0, at).trim() || null;
    value = value.slice(at + 1);
  }
  if (value.startsWith("[")) {
    const end = value.indexOf("]");
    if (end !== -1) {
      const address = value.slice(1, end).trim();
      const rest = value.slice(end + 1);
      const port = rest.startsWith(":") ? Number(rest.slice(1)) : null;
      return {
        address,
        port: Number.isInteger(port) && port !== null && port > 0 && port <= 65535 ? port : null,
        username,
      };
    }
  }
  const colon = value.lastIndexOf(":");
  if (colon > 0 && value.indexOf(":") === colon) {
    const port = Number(value.slice(colon + 1));
    if (Number.isInteger(port) && port > 0 && port <= 65535) {
      return { address: value.slice(0, colon).trim(), port, username };
    }
  }
  return { address: value.trim(), port: null, username };
}

function flattenHostObject(obj: JsonObject): JsonObject {
  const out: JsonObject = { ...obj };
  for (const key of NESTED_FLAT_KEYS) {
    const nested = obj[key];
    if (isObject(nested)) {
      Object.assign(out, nested);
    }
  }
  return out;
}

function declaredType(obj: JsonObject): string | null {
  const raw =
    pickString(obj, [
      "type",
      "protocol",
      "connect_type",
      "connectType",
      "connectionType",
      "kind",
      "sessionType",
    ]) ?? pickByKeyPattern(obj, [/(^|\.)protocol$/i, /(^|\.)type$/i]);
  return raw === null ? null : raw.trim().toLowerCase();
}

function isNonSshType(obj: JsonObject): boolean {
  const type = declaredType(obj);
  if (type === null) {
    return false;
  }
  if (type === "ssh" || type === "ssh2" || type === "sftp" || type === "bookmarks") {
    return false;
  }
  if (type.startsWith("ssh")) {
    return false;
  }
  return NON_SSH_TYPES.has(type) || type.includes("telnet") || type.includes("rdp") || type.includes("vnc");
}

function pickAddressRaw(obj: JsonObject): string | null {
  const explicit =
    pickString(obj, [
      "host",
      "hostname",
      "HostName",
      "address",
      "ip",
      "ipv4",
      "server",
      "hostName",
      "hostnameOrIp",
      "remoteHost",
      "sshHost",
    ]) ?? pickByKeyPattern(obj, [/(^|\.)hostname$/i, /(^|\.)host$/i, /(^|\.)address$/i]);
  if (explicit !== null) {
    return explicit;
  }
  // OpenSSH JSON uses Host as the alias; when HostName is omitted the alias
  // is the address too. Globs are defaults, not sessions.
  const alias = pickString(obj, ["Host"]);
  if (alias !== null && !alias.includes("*") && !alias.includes("?")) {
    return alias;
  }
  return null;
}

function looksLikeFolder(obj: JsonObject): boolean {
  const hasChildren =
    Array.isArray(obj["children"]) ||
    Array.isArray(obj["bookmarkIds"]) ||
    Array.isArray(obj["bookmarkids"]);
  return hasChildren && pickAddressRaw(obj) === null;
}

function looksLikeHost(obj: JsonObject): boolean {
  if (looksLikeFolder(obj) || isNonSshType(obj)) {
    return false;
  }
  const raw = pickAddressRaw(obj);
  if (raw === null) {
    return false;
  }
  const endpoint = parseEndpoint(raw);
  if (endpoint.address === "" || endpoint.address.includes("*")) {
    return false;
  }
  return true;
}

function pickPrivateKeyPath(obj: JsonObject): string | null {
  const arraySource = obj["privateKeys"] ?? obj["identityFiles"] ?? obj["IdentityFile"];
  if (Array.isArray(arraySource)) {
    for (const item of arraySource) {
      const path = asString(item);
      if (path !== null && !looksLikePem(path)) {
        return path;
      }
    }
  }
  const raw =
    pickString(obj, [
      "privateKeyPath",
      "privateKeyFile",
      "identityFile",
      "IdentityFile",
      "keyfile",
      "keyFile",
      "sshKey",
      "privatekey",
      "private_key_path",
      "keyPath",
    ]) ?? pickByKeyPattern(obj, [/(^|\.)privatekeypath$/i, /(^|\.)identityfile$/i]);
  if (raw === null || looksLikePem(raw)) {
    return null;
  }
  return raw;
}

function looksLikePem(value: string): boolean {
  return value.includes("BEGIN") && value.includes("PRIVATE KEY");
}

function pickAuthMethod(obj: JsonObject, privateKeyPath: string | null): SshAuthMethod {
  const raw = (
    pickString(obj, ["authType", "authMethod", "auth", "loginType", "AuthType"]) ?? ""
  ).toLowerCase();
  if (
    raw.includes("key") ||
    raw.includes("public") ||
    raw === "pk" ||
    raw === "identity" ||
    raw === "privatekey"
  ) {
    return privateKeyPath !== null ? "privateKey" : "password";
  }
  if (privateKeyPath !== null && (raw === "" || raw.includes("pass") === false)) {
    return "privateKey";
  }
  return "password";
}

function pickSecret(obj: JsonObject, authMethod: SshAuthMethod): string | null {
  if (authMethod === "privateKey") {
    return pickString(obj, ["passphrase", "keyPassphrase", "keyPassword", "passPhrase"]);
  }
  return pickString(obj, ["password", "passwd", "pass", "secret", "loginPassword"]);
}

function clip(value: string, max: number): string {
  return [...value].slice(0, max).join("");
}

function collectBookmarkGroups(value: unknown): Map<string, string> {
  const map = new Map<string, string>();
  if (!isObject(value) || !Array.isArray(value["bookmarkGroups"])) {
    return map;
  }
  for (const group of value["bookmarkGroups"]) {
    if (!isObject(group) || !Array.isArray(group["bookmarkIds"])) {
      continue;
    }
    const title = pickString(group, ["title", "name"]) ?? "";
    if (title === "" || title === "default") {
      continue;
    }
    for (const id of group["bookmarkIds"]) {
      const text = asString(id);
      if (text !== null) {
        map.set(text, title);
      }
    }
  }
  return map;
}

function parseHostObject(
  obj: JsonObject,
  inheritedGroup: string,
  groupById: Map<string, string>,
): HostSessionDraft | null {
  const flat = flattenHostObject(obj);
  if (!looksLikeHost(flat)) {
    return null;
  }
  const rawAddress = pickAddressRaw(flat);
  if (rawAddress === null) {
    return null;
  }
  const endpoint = parseEndpoint(rawAddress);
  if (endpoint.address === "" || endpoint.address.includes("*") || endpoint.address.includes("?")) {
    return null;
  }

  const openSshAlias = pickString(flat, ["Host"]);
  if (openSshAlias !== null && (openSshAlias.includes("*") || openSshAlias.includes("?"))) {
    return null;
  }
  const name =
    pickString(flat, ["name", "title", "label", "sessionName", "displayName", "caption"]) ??
    openSshAlias ??
    `${pickString(flat, ["username", "user", "user_name", "userName", "User", "login"]) ?? endpoint.username ?? DEFAULT_USERNAME}@${endpoint.address}`;

  const username =
    pickString(flat, ["username", "user", "user_name", "userName", "User", "login", "loginName"]) ??
    endpoint.username ??
    DEFAULT_USERNAME;

  const port = pickPort(flat) ?? endpoint.port ?? DEFAULT_SSH_PORT;
  const privateKeyPath = pickPrivateKeyPath(flat);
  const authMethod = pickAuthMethod(flat, privateKeyPath);
  const id = asString(flat["id"]) ?? asString(flat["_id"]);
  const mappedGroup = id === null ? undefined : groupById.get(id);
  const group =
    pickString(flat, ["group", "category", "folder", "groupName", "parent"]) ??
    mappedGroup ??
    inheritedGroup;

  if (username.trim() === "" || endpoint.address.trim() === "") {
    return null;
  }

  const resolvedKey = authMethod === "privateKey" ? privateKeyPath : null;
  if (authMethod === "privateKey" && resolvedKey === null) {
    // Key material without a path cannot be stored; fall back so the host still
    // imports and the operator can attach a key later.
    return {
      name: clip(name, MAX_NAME_CHARS),
      address: clip(endpoint.address, MAX_ADDRESS_CHARS),
      port,
      username: clip(username, MAX_USERNAME_CHARS),
      authMethod: "password",
      privateKeyPath: null,
      group: clip(group, MAX_GROUP_CHARS),
      tags: pickTags(flat),
      secret: pickSecret(flat, "password"),
    };
  }

  return {
    name: clip(name, MAX_NAME_CHARS),
    address: clip(endpoint.address, MAX_ADDRESS_CHARS),
    port,
    username: clip(username, MAX_USERNAME_CHARS),
    authMethod,
    privateKeyPath: resolvedKey,
    group: clip(group, MAX_GROUP_CHARS),
    tags: pickTags(flat),
    secret: pickSecret(flat, authMethod),
  };
}

function walk(
  value: unknown,
  group: string,
  acc: HostSessionDraft[],
  skipped: { count: number },
  groupById: Map<string, string>,
): void {
  if (Array.isArray(value)) {
    for (const item of value) {
      walk(item, group, acc, skipped, groupById);
    }
    return;
  }
  if (!isObject(value)) {
    return;
  }

  const folderName = looksLikeFolder(value)
    ? (pickString(value, ["name", "title", "label"]) ?? group)
    : group;
  const nextGroup =
    pickString(value, ["group", "category", "folder", "groupName"]) ?? folderName ?? group;

  if (isNonSshType(value)) {
    skipped.count += 1;
  } else {
    const draft = parseHostObject(value, nextGroup, groupById);
    if (draft !== null) {
      acc.push(draft);
    }
  }

  for (const [key, nested] of Object.entries(value)) {
    if (nested === value) {
      continue;
    }
    const lowered = key.toLowerCase();
    if (
      COLLECTION_KEYS.has(lowered) ||
      Array.isArray(nested) ||
      (isObject(nested) && (looksLikeFolder(nested) || looksLikeHost(nested) || COLLECTION_KEYS.has(lowered)))
    ) {
      walk(nested, nextGroup, acc, skipped, groupById);
    }
  }
}

function endpointKey(host: { address: string; port: number; username: string }): string {
  return `${host.address.toLocaleLowerCase()}|${host.port}|${host.username.toLocaleLowerCase()}`;
}

function dedupeDrafts(drafts: HostSessionDraft[]): HostSessionDraft[] {
  const seen = new Set<string>();
  const unique: HostSessionDraft[] = [];
  for (const draft of drafts) {
    const key = endpointKey(draft);
    if (seen.has(key)) {
      continue;
    }
    seen.add(key);
    unique.push(draft);
  }
  return unique;
}

/** Parses any market-common SSH session JSON into host drafts. */
export function parseHostSessionJson(text: string): HostSessionParseResult {
  const trimmed = text.replace(/^\uFEFF/, "").trim();
  if (trimmed === "") {
    throw new Error("文件是空的");
  }
  let parsed: unknown;
  try {
    parsed = JSON.parse(trimmed) as unknown;
  } catch {
    throw new Error("不是有效的 JSON");
  }
  const drafts: HostSessionDraft[] = [];
  const skipped = { count: 0 };
  walk(parsed, "", drafts, skipped, collectBookmarkGroups(parsed));
  return { drafts: dedupeDrafts(drafts), skippedNonSsh: skipped.count };
}

export function uniqueHostName(base: string, taken: Set<string>): string {
  const fallback = base.trim() === "" ? "host" : base.trim();
  const fit = (name: string): string => clip(name, MAX_NAME_CHARS);
  const candidate = fit(fallback);
  if (!taken.has(candidate.toLocaleLowerCase())) {
    return candidate;
  }
  for (let index = 2; index < 10_000; index += 1) {
    const suffix = ` (${index})`;
    const name = fit(`${clip(fallback, MAX_NAME_CHARS - suffix.length)}${suffix}`);
    if (!taken.has(name.toLocaleLowerCase())) {
      return name;
    }
  }
  return fit(`${fallback}-${Date.now()}`);
}

/** Drops hosts that already exist (same address + port + user) and uniquifies names. */
export function planHostImport(drafts: HostSessionDraft[], existing: readonly Host[]): HostImportPlan {
  const takenNames = new Set(existing.map((host) => host.name.toLocaleLowerCase()));
  const takenEndpoints = new Set(existing.map((host) => endpointKey(host)));
  const toCreate: CreateHostParams[] = [];
  let skippedDuplicate = 0;

  for (const draft of drafts) {
    if (takenEndpoints.has(endpointKey(draft))) {
      skippedDuplicate += 1;
      continue;
    }
    const name = uniqueHostName(draft.name, takenNames);
    takenNames.add(name.toLocaleLowerCase());
    takenEndpoints.add(endpointKey(draft));
    toCreate.push({
      name,
      address: draft.address,
      port: draft.port,
      username: draft.username,
      authMethod: draft.authMethod,
      privateKeyPath: draft.privateKeyPath,
      group: draft.group,
      tags: [...draft.tags],
      secret: draft.secret,
      // No session-manager export carries one; the operator adds it by hand.
      sudoSecret: null,
    });
  }

  return { toCreate, skippedDuplicate };
}

export interface ExportedBookmark {
  id: string;
  title: string;
  name: string;
  host: string;
  hostname: string;
  port: number;
  username: string;
  user: string;
  user_name: string;
  type: "ssh";
  authType: SshAuthMethod;
  password: string;
  privateKeyPath: string;
  identityFile: string;
  group: string;
  category: string;
  tags: string[];
}

export interface ExportedHostDocument {
  bookmarkGroups: Array<{ id: string; title: string; bookmarkIds: string[] }>;
  bookmarks: ExportedBookmark[];
}

/** Serializes hosts into Electerm-compatible bookmark JSON with common aliases. */
export function serializeHostSessionJson(hosts: readonly Host[]): string {
  const bookmarks: ExportedBookmark[] = hosts.map((host) => {
    const keyPath = host.privateKeyPath ?? "";
    return {
      id: host.id,
      title: host.name,
      name: host.name,
      host: host.address,
      hostname: host.address,
      port: host.port,
      username: host.username,
      user: host.username,
      user_name: host.username,
      type: "ssh",
      authType: host.authMethod,
      password: "",
      privateKeyPath: keyPath,
      identityFile: keyPath,
      group: host.group,
      category: host.group,
      tags: [...host.tags],
    };
  });

  const grouped = new Map<string, string[]>();
  for (const bookmark of bookmarks) {
    const title = bookmark.group === "" ? "default" : bookmark.group;
    const bucket = grouped.get(title);
    if (bucket === undefined) {
      grouped.set(title, [bookmark.id]);
    } else {
      bucket.push(bookmark.id);
    }
  }

  const bookmarkGroups = [...grouped.entries()].map(([title, bookmarkIds]) => ({
    id: title === "default" ? "default" : `group-${title}`,
    title,
    bookmarkIds,
  }));

  const document: ExportedHostDocument = { bookmarkGroups, bookmarks };
  return `${JSON.stringify(document, null, 2)}\n`;
}

/** Triggers a browser/webview download of a UTF-8 text file. */
export function downloadTextFile(filename: string, contents: string, mime: string): void {
  const blob = new Blob([contents], { type: `${mime};charset=utf-8` });
  const url = URL.createObjectURL(blob);
  const anchor = document.createElement("a");
  anchor.href = url;
  anchor.download = filename;
  anchor.rel = "noopener";
  document.body.appendChild(anchor);
  anchor.click();
  anchor.remove();
  window.setTimeout(() => URL.revokeObjectURL(url), 0);
}
