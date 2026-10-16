import { replaceToken, tokenizeCommand } from "./commandTokens";
import {
  commandsMatching,
  operandSpecFor,
  specFor,
  type CommandOptionSpec,
  type OperandKind,
  type OperandSpec,
} from "./commandSpecs";

export type CompleteKind = "history" | "command" | "flag" | "path";

export interface CompleteItem {
  id: string;
  kind: CompleteKind;
  label: string;
  /** Command line after this item is accepted. */
  insert: string;
  description: string;
  /** Set for path suggestions so the popup can draw a file vs folder glyph. */
  isDir?: boolean;
}

export interface CompleteHistoryEntry {
  id: string;
  value: string;
  useCount: number;
}

export interface CompletePathEntry {
  name: string;
  path: string;
  isDir: boolean;
}

export interface DraftState {
  text: string;
  /** False after arrows or unknown controls; the overlay stays hidden. */
  tracking: boolean;
}

export type CompleteKeyAction = "up" | "down" | "accept" | "close";

/** Prompt endings we treat as “you are typing a shell command”. Longer first. */
export const PROMPT_MARKERS = ["$ ", "# ", "% ", "> ", "❯ ", "➜ ", "$", "#", "%", "❯", "➜", ">"] as const;

const DEFAULT_LIMIT = 14;

export function emptyDraft(): DraftState {
  return { text: "", tracking: true };
}

/**
 * Applies bytes the operator just sent to the PTY onto the local draft.
 *
 * Printable text is appended. Enter / Ctrl+C / Ctrl+U clear it. Escape
 * sequences (arrows, function keys) drop tracking so we do not guess.
 */
export function applyPtyInput(state: DraftState, data: string): DraftState {
  if (data.includes("\u001b")) {
    return { text: "", tracking: false };
  }

  let text = state.tracking ? state.text : "";
  let tracking = true;

  for (const ch of data) {
    const code = ch.charCodeAt(0);
    if (ch === "\r" || ch === "\n") {
      text = "";
      continue;
    }
    if (ch === "\u0003" || ch === "\u0015") {
      text = "";
      continue;
    }
    if (ch === "\u0017") {
      text = text.replace(/\S+\s*$/u, "");
      continue;
    }
    if (ch === "\u007f" || ch === "\b") {
      text = [...text].slice(0, -1).join("");
      continue;
    }
    if (ch === "\f") {
      continue;
    }
    if (code < 32) {
      return { text: "", tracking: false };
    }
    text += ch;
  }

  return { text, tracking };
}

/** Text after the last prompt marker, or null when the line is not a prompt. */
export function extractDraftFromLine(line: string): string | null {
  const text = line.replace(/\s+$/u, "");
  let best = -1;
  let markerLen = 0;
  for (const marker of PROMPT_MARKERS) {
    const index = text.lastIndexOf(marker);
    if (index < 0) {
      continue;
    }
    if (index > best || (index === best && marker.length > markerLen)) {
      best = index;
      markerLen = marker.length;
    }
  }
  if (best < 0) {
    return null;
  }
  const remainder = text.slice(best + markerLen).replace(/^\s/u, "");
  const before = best === 0 ? " " : text[best - 1]!;
  const bounded = best === 0 || /[\s:\]\)]/u.test(before);
  if (bounded) {
    return remainder;
  }
  // `root@host:/var/log#` has no space before `#`, but it is still a prompt.
  if (remainder === "" && /[#$%]/.test(text[best] ?? "")) {
    return "";
  }
  return null;
}

export interface LineBuffer {
  cursorX: number;
  cursorY: number;
  /** Buffer index of the viewport top when fully scrolled down. Defaults to 0. */
  baseY?: number;
  type?: "normal" | "alternate";
  getLine(y: number): { translateToString(trimRight: boolean): string } | undefined;
}

/** Draft after the prompt on the cursor row, or null when it is not a prompt. */
export function draftFromBuffer(buffer: LineBuffer): string | null {
  if (buffer.type === "alternate") {
    return null;
  }
  const row = buffer.getLine((buffer.baseY ?? 0) + buffer.cursorY);
  if (row === undefined) {
    return null;
  }
  return extractDraftFromLine(row.translateToString(true));
}

export function looksLikePath(token: string): boolean {
  const value = unwrapQuotes(token);
  return (
    value.startsWith("/") ||
    value.startsWith("~/") ||
    value.startsWith("./") ||
    value.startsWith("../") ||
    value.includes("/")
  );
}

export type PathInsertMode = "replace" | "append";

export interface PathLookup {
  dir: string;
  prefix: string;
  /** Insert the bare name (cwd) rather than the absolute path. */
  relative: boolean;
  mode: PathInsertMode;
  kind: OperandKind;
}

/**
 * Directory to list and the leftover prefix of the last path token.
 * Also fires when a known command is ready for a file/dir operand.
 */
export function pathLookup(draft: string, cwd: string | null = null): PathLookup | null {
  const tokens = tokenizeCommand(draft);
  const trailingSpace = /\s$/u.test(draft);
  const last = trailingSpace ? "" : (tokens.at(-1)?.text ?? "");
  const home = cwd === null || cwd === "" ? "~" : cwd;
  const operand = operandSpecFor(tokens.map((token) => token.text));
  const fileState = fileOperandState(draft, operand);

  if (!trailingSpace && last !== "" && looksLikePath(last)) {
    if (operand === null) {
      return null;
    }
    const split = splitPathToken(last);
    return {
      ...split,
      relative: false,
      mode: "replace",
      kind: operand.kind,
    };
  }

  if (fileState === "none" || operand === null) {
    return null;
  }
  return {
    dir: home,
    prefix: fileState === "replace" ? last : "",
    relative: true,
    mode: fileState,
    kind: operand.kind,
  };
}

function splitPathToken(token: string): { dir: string; prefix: string } {
  const raw = unwrapQuotes(token);
  const slash = raw.lastIndexOf("/");
  if (slash < 0) {
    return { dir: ".", prefix: raw };
  }
  const dir = slash === 0 ? "/" : raw.slice(0, slash);
  return { dir: dir === "" ? "/" : dir, prefix: raw.slice(slash + 1) };
}

export function fileOperandState(
  draft: string,
  operand: OperandSpec | null = operandSpecFor(tokenizeCommand(draft).map((token) => token.text)),
): "none" | PathInsertMode {
  if (operand === null) {
    return "none";
  }
  const tokens = tokenizeCommand(draft);
  const trailingSpace = /\s$/u.test(draft);
  if (tokens.length === 0) {
    return "none";
  }
  const first = tokens[0]?.text;
  const argsStart =
    first === "sudo" && tokens.length > 1 && tokens[1]?.text.startsWith("-") !== true
      ? 2
      : first === "git"
        ? 2
        : 1;
  if (tokens.length < argsStart && !trailingSpace) {
    return "none";
  }
  if (tokens.length <= argsStart && !trailingSpace) {
    return "none";
  }
  const args = tokens.slice(argsStart).map((token) => token.text);
  const valueFlags = new Set(operand.valueFlags);
  let index = 0;
  let positionals = 0;
  while (index < args.length) {
    const token = args[index]!;
    const isLast = index === args.length - 1 && !trailingSpace;
    if (token.startsWith("-")) {
      const name = token.includes("=") ? token.slice(0, token.indexOf("=")) : token;
      const takesValue = valueFlags.has(name) && !token.includes("=") && token !== "-";
      if (isLast) {
        return takesValue || token === "-" || token === "--" ? "none" : "append";
      }
      if (takesValue) {
        if (index + 1 >= args.length) {
          return "none";
        }
        index += 2;
        continue;
      }
      index += 1;
      continue;
    }
    if (isLast) {
      return positionals >= operand.skipOperands ? "replace" : "none";
    }
    positionals += 1;
    index += 1;
  }
  return positionals >= operand.skipOperands ? "append" : "none";
}

const LOG_BASENAMES = new Set(["syslog", "messages", "maillog", "secure", "dmesg", "kern", "auth"]);

export function isCompressedName(name: string): boolean {
  return /\.(?:gz|xz|bz2|zst|zip|tgz)$/iu.test(name) || /\.tar(?:\.(?:gz|bz2|xz))?$/iu.test(name);
}

export function isLogName(name: string): boolean {
  const base = name.toLowerCase();
  if (LOG_BASENAMES.has(base)) {
    return true;
  }
  return (
    /\.(log|out|err)(?:\.\d+)?(?:\.(?:gz|xz|bz2))?$/iu.test(name) ||
    /(?:^|[._-])log(?:s|file)?(?:[._-]|\d*$)/iu.test(name)
  );
}

const TEXT_EXTENSIONS = new Set([
  "txt",
  "md",
  "json",
  "yml",
  "yaml",
  "xml",
  "conf",
  "cfg",
  "ini",
  "toml",
  "csv",
  "log",
  "out",
  "err",
  "sh",
  "bash",
  "zsh",
  "ps1",
  "py",
  "js",
  "mjs",
  "ts",
  "tsx",
  "jsx",
  "vue",
  "rs",
  "go",
  "java",
  "c",
  "cc",
  "cpp",
  "h",
  "hpp",
  "sql",
  "html",
  "htm",
  "css",
  "scss",
  "php",
  "rb",
  "pl",
  "lua",
  "properties",
  "env",
  "service",
]);

const ARCHIVE_EXTENSIONS = new Set(["tar", "tgz", "gz", "bz2", "xz", "zip", "zst"]);

export function isTextName(name: string): boolean {
  if (isCompressedName(name)) {
    return false;
  }
  if (isLogName(name) || /^(?:readme|license|makefile|dockerfile|jenkinsfile|gemfile|procfile|vagrantfile)(?:\.[a-z0-9]+)?$/iu.test(name)) {
    return true;
  }
  const dot = name.lastIndexOf(".");
  if (dot <= 0) {
    return false;
  }
  return TEXT_EXTENSIONS.has(name.slice(dot + 1).toLowerCase());
}

export function isArchiveName(name: string): boolean {
  const lower = name.toLowerCase();
  return (
    ARCHIVE_EXTENSIONS.has(lower.slice(lower.lastIndexOf(".") + 1)) ||
    /\.(?:tar\.(?:gz|bz2|xz)|tgz)$/u.test(lower)
  );
}

/** Whether this entry is something the current command can actually open or enter. */
export function pathFitsCommand(entry: CompletePathEntry, kind: OperandKind): boolean {
  if (kind === "dir") {
    return entry.isDir;
  }
  if (kind === "log") {
    if (entry.isDir) {
      return /log/iu.test(entry.name);
    }
    return isLogName(entry.name) && !isCompressedName(entry.name);
  }
  if (kind === "text") {
    return entry.isDir || isTextName(entry.name);
  }
  if (kind === "archive") {
    return entry.isDir || isArchiveName(entry.name);
  }
  return true;
}

function pathRank(entry: CompletePathEntry, kind: OperandKind, prefix: string): number {
  const name = entry.name.toLowerCase();
  const needle = prefix.toLowerCase();
  if (needle !== "" && !name.startsWith(needle)) {
    return -1;
  }
  if (!pathFitsCommand(entry, kind)) {
    return -1;
  }
  let score = needle !== "" && name.startsWith(needle) ? 80 : 20;
  if (entry.isDir) {
    score += kind === "dir" ? 40 : 12;
  } else if (kind === "log") {
    score += 50;
  } else if (kind === "text" || kind === "archive") {
    score += 30;
  } else {
    score += 20;
  }
  return score;
}

function pathDescription(entry: CompletePathEntry, kind: OperandKind): string {
  if (entry.isDir) {
    return "目录";
  }
  if (kind === "log") {
    return "日志文件";
  }
  if (kind === "archive") {
    return "压缩包";
  }
  if (kind === "text") {
    return "文本文件";
  }
  return "文件";
}

export function buildSuggestions(input: {
  draft: string;
  history: readonly CompleteHistoryEntry[];
  paths?: readonly CompletePathEntry[];
  includeHistory: boolean;
  includeFlags: boolean;
  includePaths: boolean;
  pathMode?: PathInsertMode;
  pathRelative?: boolean;
  operandKind?: OperandKind;
  limit?: number;
}): CompleteItem[] {
  const draft = input.draft;
  if (draft.length === 0) {
    return [];
  }
  const limit = input.limit ?? DEFAULT_LIMIT;
  const historyItems: CompleteItem[] = [];
  const commandItems: CompleteItem[] = [];
  const flagItems: CompleteItem[] = [];
  const pathItems: CompleteItem[] = [];
  const seen = new Set<string>();
  const tokens = tokenizeCommand(draft);
  const trailingSpace = /\s$/u.test(draft);
  const command = tokens[0]?.text ?? "";
  const last = trailingSpace ? "" : (tokens.at(-1)?.text ?? "");
  const operand = operandSpecFor(tokens.map((token) => token.text));
  const fileState = input.pathMode ?? fileOperandState(draft, operand);
  const listingFiles = fileState !== "none";

  const push = (target: CompleteItem[], item: CompleteItem): void => {
    if (item.insert === draft || seen.has(item.id)) {
      return;
    }
    seen.add(item.id);
    target.push(item);
  };

  if (input.includeHistory && !listingFiles) {
    for (const entry of input.history) {
      if (!entry.value.startsWith(draft)) {
        continue;
      }
      push(historyItems, {
        id: `history:${entry.id}`,
        kind: "history",
        label: entry.value,
        insert: entry.value,
        description: entry.useCount > 0 ? `来自历史 · 用过 ${entry.useCount} 次` : "来自历史",
      });
    }
  }

  if (input.includeFlags && tokens.length <= 1 && !trailingSpace) {
    for (const spec of commandsMatching(command === "" ? draft : command)) {
      if (spec.name === command) {
        continue;
      }
      push(commandItems, {
        id: `command:${spec.name}`,
        kind: "command",
        label: spec.name,
        insert: `${spec.name} `,
        description: spec.description,
      });
    }
  }

  if (input.includeFlags && command !== "") {
    const spec = specFor(command);
    if (spec !== undefined) {
      const head = optionHead(draft, tokens.length, trailingSpace, last, command);
      if (tokens.length <= 1 || (tokens.length === 2 && !trailingSpace)) {
        addOptions(push, commandItems, spec.subcommands ?? [], "command", command, last, tokens, trailingSpace, head);
      }
      const flagOk =
        tokens.length <= 1 || trailingSpace || last.startsWith("-") || last === "";
      if (flagOk) {
        addOptions(push, flagItems, spec.flags, "flag", command, last, tokens, trailingSpace, head);
      }
    }
  }

  if (input.includePaths && input.paths !== undefined && fileState !== "none") {
    const kind = input.operandKind ?? operand?.kind ?? "any";
    const prefix = fileState === "replace" && !looksLikePath(last) ? last : pathPrefixOf(last);
    const ranked = input.paths
      .map((entry) => ({ entry, score: pathRank(entry, kind, prefix) }))
      .filter((row) => row.score >= 0)
      .sort((left, right) => right.score - left.score || left.entry.name.localeCompare(right.entry.name));
    const relative = input.pathRelative ?? !looksLikePath(last);
    for (const { entry } of ranked) {
      const source = shellQuotePath(relative ? entry.name : entry.path);
      const nextToken = entry.isDir ? `${source.replace(/\/$/u, "")}/` : `${source} `;
      const insert =
        fileState === "replace" && last !== "" && tokens.at(-1) !== undefined
          ? replaceToken(draft, tokens.at(-1)!, nextToken)
          : `${draft.replace(/\s+$/u, "")} ${nextToken}`;
      push(pathItems, {
        id: `path:${entry.path}`,
        kind: "path",
        label: entry.name,
        insert,
        description: pathDescription(entry, kind),
        isDir: entry.isDir,
      });
    }
  }

  if (listingFiles && pathItems.length > 0) {
    return pathItems.slice(0, 14);
  }
  return [...historyItems, ...commandItems, ...flagItems, ...pathItems].slice(0, limit);
}

const SHELL_SAFE = /^[\w@%+=:,./~-]+$/u;

/**
 * Quotes a path for a POSIX shell when it has spaces or metacharacters, so
 * accepting `my app.log` does not turn into two arguments. A leading `~/`
 * stays outside the quotes so the shell still expands it.
 */
export function shellQuotePath(path: string): string {
  if (path === "" || SHELL_SAFE.test(path)) {
    return path;
  }
  const home = path.startsWith("~/") ? "~/" : "";
  const rest = path.slice(home.length).replace(/\/$/u, "");
  const trailing = path.endsWith("/") && rest !== "" ? "/" : "";
  return `${home}'${rest.replaceAll("'", "'\\''")}'${trailing}`;
}

function pathPrefixOf(token: string): string {
  if (!looksLikePath(token)) {
    return token;
  }
  return splitPathToken(token).prefix;
}

function addOptions(
  push: (target: CompleteItem[], item: CompleteItem) => void,
  target: CompleteItem[],
  options: readonly CommandOptionSpec[],
  kind: "command" | "flag",
  command: string,
  last: string,
  tokens: readonly { text: string }[],
  trailingSpace: boolean,
  head: string,
): void {
  const editingFirst = tokens.length <= 1 && !trailingSpace;
  const lastLooksLikeOption = last.startsWith("-") || (!editingFirst && last !== command);
  const canSuggest = editingFirst || trailingSpace || lastLooksLikeOption;
  if (!canSuggest) {
    return;
  }
  const prefix = editingFirst || trailingSpace ? "" : last;
  for (const option of options) {
    if (prefix !== "" && !option.token.startsWith(prefix)) {
      continue;
    }
    if (tokens.some((token) => token.text === option.token) && option.token !== last) {
      continue;
    }
    const insert = editingFirst ? `${command} ${option.token} ` : `${head}${option.token} `;
    push(target, {
      id: `${kind}:${command}:${option.token}`,
      kind,
      label: option.token,
      insert,
      description: option.description,
    });
  }
}

function optionHead(
  draft: string,
  tokenCount: number,
  trailingSpace: boolean,
  last: string,
  command: string,
): string {
  if (tokenCount <= 1 && !trailingSpace) {
    return `${command} `;
  }
  if (trailingSpace) {
    return draft.replace(/\s+$/u, " ");
  }
  return draft.slice(0, Math.max(0, draft.length - last.length));
}

/** Bytes to send so the remote line becomes `item.insert`, plus the next draft. */
export function acceptDelta(
  draft: string,
  item: CompleteItem,
): { send: string; nextDraft: string } {
  const nextDraft = item.insert;
  if (nextDraft.startsWith(draft)) {
    return { send: nextDraft.slice(draft.length), nextDraft };
  }
  const shared = sharedPrefixLength(draft, nextDraft);
  const remove = [...draft].length - shared;
  const insert = [...nextDraft].slice(shared).join("");
  return { send: "\u007f".repeat(remove) + insert, nextDraft };
}

export function retainSelection(items: readonly CompleteItem[], selectedId: string | null): number {
  if (selectedId !== null) {
    const index = items.findIndex((item) => item.id === selectedId);
    if (index >= 0) {
      return index;
    }
  }
  return 0;
}

export function moveSelection(count: number, current: number, delta: number): number {
  if (count <= 0) {
    return 0;
  }
  return (current + delta + count) % count;
}

/**
 * Keys the overlay owns while it is open. `null` means leave the event to xterm.
 * keypress / keyup of the same keys should be swallowed by the caller.
 */
export function completeKeyAction(
  event: { type: string; key: string; ctrlKey: boolean; altKey: boolean; metaKey: boolean; shiftKey: boolean },
  open: boolean,
): CompleteKeyAction | null {
  if (event.type !== "keydown" || !open) {
    return null;
  }
  if (event.altKey || event.metaKey || event.ctrlKey) {
    return null;
  }
  if (event.key === "ArrowUp") {
    return "up";
  }
  if (event.key === "ArrowDown") {
    return "down";
  }
  if (event.key === "Tab" && !event.shiftKey) {
    return "accept";
  }
  if (event.key === "Escape") {
    return "close";
  }
  return null;
}

export function isCompleteNavKey(key: string): boolean {
  return key === "ArrowUp" || key === "ArrowDown" || key === "Tab" || key === "Escape";
}

export interface PopupAnchor {
  left: number;
  top: number;
  placement: "below" | "above";
}

export function placePopup(input: {
  cursorX: number;
  cursorY: number;
  cellHeight: number;
  hostWidth: number;
  hostHeight: number;
  popupWidth: number;
  popupHeight: number;
  gap?: number;
}): PopupAnchor {
  const gap = input.gap ?? 6;
  const left = clamp(input.cursorX, 8, Math.max(8, input.hostWidth - input.popupWidth - 8));
  const below = input.cursorY + gap;
  if (below + input.popupHeight <= input.hostHeight - 8) {
    return { left, top: below, placement: "below" };
  }
  const above = input.cursorY - input.cellHeight - gap - input.popupHeight;
  return { left, top: Math.max(8, above), placement: "above" };
}

function sharedPrefixLength(left: string, right: string): number {
  const a = [...left];
  const b = [...right];
  const n = Math.min(a.length, b.length);
  let index = 0;
  while (index < n && a[index] === b[index]) {
    index += 1;
  }
  return index;
}

function unwrapQuotes(token: string): string {
  if (
    token.length >= 2 &&
    ((token.startsWith('"') && token.endsWith('"')) || (token.startsWith("'") && token.endsWith("'")))
  ) {
    return token.slice(1, -1);
  }
  return token;
}

function clamp(value: number, min: number, max: number): number {
  return Math.min(max, Math.max(min, value));
}
