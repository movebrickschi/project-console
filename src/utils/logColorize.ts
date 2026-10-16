/** Client-side colour for log-like PTY output that never shipped ANSI.
 *
 * A selected scheme only paints default fg/bg and the 16 ANSI slots. `tail -f`
 * of a log file is plain text, so every cell would otherwise be the foreground
 * colour. Tokens carry 16-colour indices (not RGB) so switching the scheme
 * recolours already-written cells. */
import type { TerminalPalette } from "./terminalPalette";

export interface LogColorToken {
  text: string;
  /** 0–15 ANSI index, or null for the scheme's default foreground. */
  fg: number | null;
  bold?: boolean;
}

export const ANSI_PALETTE_KEYS = [
  "black",
  "red",
  "green",
  "yellow",
  "blue",
  "magenta",
  "cyan",
  "white",
  "brightBlack",
  "brightRed",
  "brightGreen",
  "brightYellow",
  "brightBlue",
  "brightMagenta",
  "brightCyan",
  "brightWhite",
] as const satisfies ReadonlyArray<keyof TerminalPalette>;

const ESC = "\u001b";
const LEVEL_WORD = "TRACE|DEBUG|INFO|WARN(?:ING)?|ERROR|FATAL|CRITICAL";
const ISO_TS = /^\d{4}-\d{2}-\d{2}(?:[T ]\d{2}:\d{2}:\d{2}(?:[.,]\d+)?(?:Z|[+-]\d{2}:?\d{2})?)?/;
const KV_KEY = /^(?:[A-Za-z_][A-Za-z0-9_.-]*)/;
const LOGGER = /^(?:[a-z][a-zA-Z0-9_]*\.)+[A-Z][A-Za-zA-Z0-9_$]*/;
const HTTP_METHOD = /^(?:GET|POST|PUT|PATCH|DELETE|HEAD|OPTIONS|TRACE)\b/;
const URL = /^(?:https?:\/\/|\/)[^\s"'<>]+/;
const BRACKET_LEVEL = new RegExp(`^\\[(?:${LEVEL_WORD})\\]`, "i");
const BARE_LEVEL = new RegExp(`^(?:${LEVEL_WORD})\\b`, "i");
const BRACKET_RUN = /^\[[^\]]{1,120}\]/;
const JSON_STRING = /^"(?:\\.|[^"\\])*"/;
const JSON_NUMBER = /^-?\d+(?:\.\d+)?(?:[eE][+-]?\d+)?/;
const JSON_KEYWORD = /^(?:true|false|null)/;
const JSON_KEYISH = /"[^"]+"\s*:/;

/** C0 besides tab / LF / CR — those belong in ordinary log text. */
const INTERACTIVE_BYTE = (byte: number): boolean =>
  byte === 0x1b || (byte < 32 && byte !== 9 && byte !== 10 && byte !== 13);

export function ansiColor(palette: TerminalPalette, index: number | null): string | null {
  if (index === null || index < 0 || index > 15) {
    return null;
  }
  return palette[ANSI_PALETTE_KEYS[index] ?? "foreground"];
}

export function tokensToAnsi(tokens: LogColorToken[]): string {
  let out = "";
  for (const token of tokens) {
    if (token.text === "") {
      continue;
    }
    if (token.fg === null && token.bold !== true) {
      out += token.text;
      continue;
    }
    const codes: string[] = [];
    if (token.bold === true) {
      codes.push("1");
    }
    if (token.fg !== null) {
      codes.push(token.fg < 8 ? String(30 + token.fg) : String(90 + token.fg - 8));
    }
    out += `${ESC}[${codes.join(";")}m${token.text}${ESC}[0m`;
  }
  return out;
}

export function looksLikeLog(line: string): boolean {
  const trimmed = line.trim();
  if (trimmed.length < 8) {
    return false;
  }
  if (ISO_TS.test(trimmed)) {
    return true;
  }
  if (BRACKET_LEVEL.test(trimmed) || new RegExp(`\\[(?:${LEVEL_WORD})\\]`, "i").test(trimmed)) {
    return true;
  }
  if (/\b(?:level|lvl|severity|log_level)=/i.test(trimmed)) {
    return true;
  }
  if (new RegExp(`^(?:${LEVEL_WORD})\\b`, "i").test(trimmed)) {
    return true;
  }
  if (trimmed.startsWith("{") && JSON_KEYISH.test(trimmed)) {
    return true;
  }
  const pairs = trimmed.match(/\b[A-Za-z_][A-Za-z0-9_.-]*=\S+/g);
  return pairs !== null && pairs.length >= 2;
}

/** True when the unfinished fragment is worth holding for a following newline. */
export function looksLikeLogPrefix(text: string): boolean {
  const trimmed = text.trimStart();
  if (trimmed.length === 0) {
    return false;
  }
  if (ISO_TS.test(trimmed)) {
    return true;
  }
  if (/^(?:ts|time|timestamp|date)=/i.test(trimmed)) {
    return true;
  }
  if (BRACKET_LEVEL.test(trimmed) || BARE_LEVEL.test(trimmed)) {
    return true;
  }
  if (trimmed.startsWith("{")) {
    return true;
  }
  return /\b(?:level|lvl|severity)=/i.test(trimmed);
}

export function tokenizeLogLine(line: string): LogColorToken[] | null {
  if (line.includes(ESC) || !looksLikeLog(line)) {
    return null;
  }
  return tokenize(line);
}

export interface LogPaintSegment {
  text: string;
  fg: number | null;
  bold?: boolean;
  matchIndex: number | null;
}

interface OffsetToken extends LogColorToken {
  start: number;
  end: number;
}

/** Tokenises a whole buffer so find-highlights can share the same offsets. */
export function tokenizeLogDocument(text: string, enabled: boolean): OffsetToken[] {
  if (!enabled) {
    return text === "" ? [] : [{ text, fg: null, start: 0, end: text.length }];
  }
  const tokens: OffsetToken[] = [];
  let offset = 0;
  for (const part of text.split(/(\n)/)) {
    if (part === "\n") {
      tokens.push({ text: "\n", fg: null, start: offset, end: offset + 1 });
      offset += 1;
      continue;
    }
    const coloured = tokenizeLogLine(part) ?? [{ text: part, fg: null }];
    for (const token of coloured) {
      tokens.push({
        ...token,
        start: offset,
        end: offset + token.text.length,
      });
      offset += token.text.length;
    }
  }
  return tokens;
}

export function paintLogText(
  text: string,
  matches: ReadonlyArray<{ start: number; end: number }>,
  enabled: boolean,
): LogPaintSegment[] {
  return overlayMatches(tokenizeLogDocument(text, enabled), matches);
}

function overlayMatches(
  tokens: OffsetToken[],
  matches: ReadonlyArray<{ start: number; end: number }>,
): LogPaintSegment[] {
  if (tokens.length === 0) {
    return [];
  }
  if (matches.length === 0) {
    return tokens.map((token) => ({
      text: token.text,
      fg: token.fg,
      ...(token.bold === true ? { bold: true } : {}),
      matchIndex: null,
    }));
  }
  const segments: LogPaintSegment[] = [];
  for (const token of tokens) {
    let cursor = token.start;
    for (const [index, match] of matches.entries()) {
      if (match.end <= cursor || match.start >= token.end) {
        continue;
      }
      const from = Math.max(cursor, match.start);
      const to = Math.min(token.end, match.end);
      if (from > cursor) {
        segments.push(paintSlice(token, cursor, from, null));
      }
      segments.push(paintSlice(token, from, to, index));
      cursor = to;
    }
    if (cursor < token.end) {
      segments.push(paintSlice(token, cursor, token.end, null));
    }
  }
  return segments;
}

function paintSlice(
  token: OffsetToken,
  from: number,
  to: number,
  matchIndex: number | null,
): LogPaintSegment {
  return {
    text: token.text.slice(from - token.start, to - token.start),
    fg: token.fg,
    ...(token.bold === true ? { bold: true } : {}),
    matchIndex,
  };
}

export function colorizeLogLine(line: string): string {
  let body = line;
  let suffix = "";
  if (body.endsWith("\r")) {
    suffix = "\r";
    body = body.slice(0, -1);
  }
  const tokens = tokenizeLogLine(body);
  return tokens === null ? line : tokensToAnsi(tokens) + suffix;
}

/** Colour every complete line; fragments without a newline stay untouched. */
export function colorizeLogText(text: string): string {
  const parts = text.split(/(\r?\n)/);
  let out = "";
  for (const part of parts) {
    if (part === "" || part === "\n" || part === "\r\n") {
      out += part;
      continue;
    }
    out += colorizeLogLine(part);
  }
  return out;
}

export interface LogColorizeStreamOptions {
  enabled: () => boolean;
  /** How long to hold a log-like fragment that has not seen a newline yet. */
  flushDelayMs?: number;
}

/**
 * Decodes a PTY byte stream and colours complete log lines.
 *
 * Interactive output (ESC / C0) is forwarded as the original bytes so vim and
 * htop keep their own colouring. A prompt that does not look like a log is
 * emitted immediately; only a log-like prefix is held until the newline (or a
 * short timeout) so `tail -f` still paints as whole lines.
 */
export class LogColorizeStream {
  private pending = "";
  private timer: ReturnType<typeof setTimeout> | null = null;
  private readonly decoder = new TextDecoder("utf-8");
  /** Bytes of a UTF-8 character split across chunks, held back undecoded. */
  private carry: Uint8Array = new Uint8Array(0);
  private readonly delayMs: number;

  constructor(
    private readonly emit: (data: string | Uint8Array) => void,
    private readonly options: LogColorizeStreamOptions,
  ) {
    this.delayMs = options.flushDelayMs ?? 24;
  }

  writeBytes(bytes: Uint8Array): void {
    if (bytes.length === 0) {
      return;
    }
    if (!this.options.enabled() || bytesLookInteractive(bytes)) {
      // The held-back half of a character goes out with these bytes, so the
      // terminal's own decoder sees it whole instead of two U+FFFDs.
      this.emitPendingRaw();
      this.emit(this.takeCarry(bytes));
      return;
    }
    const joined = this.takeCarry(bytes);
    const cut = joined.length - incompleteUtf8Tail(joined);
    this.carry = joined.slice(cut);
    this.writeText(this.decoder.decode(joined.subarray(0, cut)));
  }

  private takeCarry(bytes: Uint8Array): Uint8Array {
    if (this.carry.length === 0) {
      return bytes;
    }
    const joined = new Uint8Array(this.carry.length + bytes.length);
    joined.set(this.carry);
    joined.set(bytes, this.carry.length);
    this.carry = new Uint8Array(0);
    return joined;
  }

  dispose(): void {
    this.clearTimer();
    this.flushDecoder();
    this.emitPendingRaw();
  }

  private writeText(text: string): void {
    if (text === "") {
      return;
    }
    this.clearTimer();
    if (text.includes("\r") && !text.includes("\n")) {
      this.emitPendingRaw();
      this.emit(text);
      return;
    }
    this.pending += text;
    const cut = this.pending.lastIndexOf("\n");
    if (cut >= 0) {
      const complete = this.pending.slice(0, cut + 1);
      this.pending = this.pending.slice(cut + 1);
      this.emit(colorizeLogText(complete));
    }
    if (this.pending.length > 65_536) {
      this.emit(colorizeLogText(this.pending));
      this.pending = "";
      return;
    }
    if (this.pending === "") {
      return;
    }
    if (!looksLikeLogPrefix(this.pending)) {
      this.emit(this.pending);
      this.pending = "";
      return;
    }
    this.timer = setTimeout(() => {
      this.timer = null;
      this.emitPendingColored();
    }, this.delayMs);
  }

  private flushDecoder(): void {
    if (this.carry.length > 0) {
      this.pending += this.decoder.decode(this.carry);
      this.carry = new Uint8Array(0);
    }
  }

  private emitPendingRaw(): void {
    this.clearTimer();
    if (this.pending === "") {
      return;
    }
    this.emit(this.pending);
    this.pending = "";
  }

  private emitPendingColored(): void {
    if (this.pending === "") {
      return;
    }
    this.emit(colorizeLogText(this.pending));
    this.pending = "";
  }

  private clearTimer(): void {
    if (this.timer !== null) {
      clearTimeout(this.timer);
      this.timer = null;
    }
  }
}

/** How many trailing bytes start a UTF-8 sequence the chunk does not finish. */
function incompleteUtf8Tail(bytes: Uint8Array): number {
  const limit = Math.min(3, bytes.length);
  for (let back = 1; back <= limit; back += 1) {
    const byte = bytes[bytes.length - back] ?? 0;
    if ((byte & 0xc0) === 0x80) {
      continue;
    }
    const need = byte >= 0xf0 ? 4 : byte >= 0xe0 ? 3 : byte >= 0xc0 ? 2 : 1;
    return need > back ? back : 0;
  }
  return 0;
}

function bytesLookInteractive(bytes: Uint8Array): boolean {
  for (const byte of bytes) {
    if (INTERACTIVE_BYTE(byte)) {
      return true;
    }
  }
  return false;
}

function tokenize(line: string): LogColorToken[] {
  const tokens: LogColorToken[] = [];
  let index = 0;
  while (index < line.length) {
    const ws = takeWhile(line, index, isSpace);
    if (ws.length > 0) {
      tokens.push({ text: ws, fg: null });
      index += ws.length;
      continue;
    }

    const timestamp = matchAt(line, index, ISO_TS);
    if (timestamp !== null) {
      tokens.push({ text: timestamp, fg: 6 });
      index += timestamp.length;
      continue;
    }

    const bracketLevel = matchAt(line, index, BRACKET_LEVEL);
    if (bracketLevel !== null) {
      tokens.push({ text: bracketLevel, fg: levelFg(bracketLevel), bold: true });
      index += bracketLevel.length;
      continue;
    }

    const bareLevel = matchAt(line, index, BARE_LEVEL);
    if (bareLevel !== null) {
      tokens.push({ text: bareLevel, fg: levelFg(bareLevel), bold: true });
      index += bareLevel.length;
      continue;
    }

    if (line[index] === "{") {
      const json = extractBalanced(line, index, "{", "}");
      tokens.push(...tokenizeJson(json));
      index += json.length;
      continue;
    }

    if (line[index] === "[") {
      const thread = matchAt(line, index, BRACKET_RUN);
      if (thread !== null) {
        tokens.push({ text: thread, fg: 8 });
        index += thread.length;
        continue;
      }
    }

    const logger = matchAt(line, index, LOGGER);
    if (logger !== null) {
      tokens.push({ text: logger, fg: 4 });
      index += logger.length;
      continue;
    }

    const method = matchAt(line, index, HTTP_METHOD);
    if (method !== null) {
      tokens.push({ text: method, fg: 5, bold: true });
      index += method.length;
      continue;
    }

    const url = matchAt(line, index, URL);
    if (url !== null) {
      tokens.push({ text: url, fg: 6 });
      index += url.length;
      continue;
    }

    const kv = matchKv(line, index);
    if (kv !== null) {
      tokens.push({ text: kv.key, fg: 4 });
      tokens.push({ text: "=", fg: 8 });
      tokens.push({ text: kv.value, fg: valueFg(kv.key, kv.value), bold: isLevelKey(kv.key) });
      index += kv.key.length + 1 + kv.value.length;
      continue;
    }

    const word = takeWhile(line, index, (ch) => !isSpace(ch));
    tokens.push({ text: word, fg: null });
    index += word.length;
  }
  return tokens;
}

function tokenizeJson(json: string): LogColorToken[] {
  const tokens: LogColorToken[] = [];
  let index = 0;
  let lastKey = "";
  while (index < json.length) {
    const rest = json.slice(index);
    const space = rest.match(/^\s+/);
    if (space !== null) {
      tokens.push({ text: space[0], fg: null });
      index += space[0].length;
      continue;
    }
    const text = matchAt(json, index, JSON_STRING);
    if (text !== null) {
      const after = json.slice(index + text.length).match(/^\s*:/);
      if (after !== null) {
        lastKey = text.slice(1, -1);
        tokens.push({ text, fg: 6 });
      } else if (isLevelKey(lastKey)) {
        tokens.push({ text, fg: levelFg(text.slice(1, -1)), bold: true });
      } else {
        tokens.push({ text, fg: 2 });
      }
      index += text.length;
      continue;
    }
    const number = matchAt(json, index, JSON_NUMBER);
    if (number !== null) {
      tokens.push({ text: number, fg: 3 });
      index += number.length;
      continue;
    }
    const keyword = matchAt(json, index, JSON_KEYWORD);
    if (keyword !== null) {
      tokens.push({ text: keyword, fg: 5 });
      index += keyword.length;
      continue;
    }
    tokens.push({ text: json[index] ?? "", fg: 8 });
    index += 1;
  }
  return tokens;
}

function matchKv(line: string, index: number): { key: string; value: string } | null {
  const key = matchAt(line, index, KV_KEY);
  if (key === null) {
    return null;
  }
  const equalsAt = index + key.length;
  if (line[equalsAt] !== "=") {
    return null;
  }
  const valueStart = equalsAt + 1;
  const quote = line[valueStart];
  if (quote === '"' || quote === "'") {
    return { key, value: takeQuoted(line, valueStart, quote) };
  }
  if (isTimeKey(key)) {
    const timestamp = matchAt(line, valueStart, ISO_TS);
    return { key, value: timestamp ?? takeUntilKvSep(line, valueStart) };
  }
  return { key, value: takeUntilKvSep(line, valueStart) };
}

function takeQuoted(line: string, start: number, quote: string): string {
  let index = start + 1;
  while (index < line.length) {
    if (line[index] === "\\") {
      index += 2;
      continue;
    }
    if (line[index] === quote) {
      return line.slice(start, index + 1);
    }
    index += 1;
  }
  return line.slice(start);
}

function takeUntilKvSep(line: string, start: number): string {
  let index = start;
  while (index < line.length) {
    const ch = line[index];
    if (ch === "\t") {
      break;
    }
    if (ch === " " && KV_KEY.test(line.slice(index + 1)) && line.includes("=", index + 1)) {
      const peek = matchAt(line, index + 1, KV_KEY);
      if (peek !== null && line[index + 1 + peek.length] === "=") {
        break;
      }
    }
    index += 1;
  }
  return line.slice(start, index);
}

function extractBalanced(line: string, start: number, open: string, close: string): string {
  let depth = 0;
  let inString = false;
  let escape = false;
  for (let index = start; index < line.length; index += 1) {
    const ch = line[index];
    if (inString) {
      if (escape) {
        escape = false;
        continue;
      }
      if (ch === "\\") {
        escape = true;
        continue;
      }
      if (ch === '"') {
        inString = false;
      }
      continue;
    }
    if (ch === '"') {
      inString = true;
      continue;
    }
    if (ch === open) {
      depth += 1;
    } else if (ch === close) {
      depth -= 1;
      if (depth === 0) {
        return line.slice(start, index + 1);
      }
    }
  }
  return line.slice(start);
}

function matchAt(text: string, index: number, pattern: RegExp): string | null {
  const match = pattern.exec(text.slice(index));
  return match?.[0] ?? null;
}

function takeWhile(text: string, start: number, pred: (ch: string) => boolean): string {
  let index = start;
  while (index < text.length && pred(text[index] ?? "")) {
    index += 1;
  }
  return text.slice(start, index);
}

function isSpace(ch: string): boolean {
  return ch === " " || ch === "\t";
}

function isTimeKey(key: string): boolean {
  return /^(?:ts|time|timestamp|date)$/i.test(key);
}

function isLevelKey(key: string): boolean {
  return /^(?:level|lvl|severity|log_level)$/i.test(key);
}

function levelFg(raw: string): number {
  switch (raw.replace(/[[\]"]/g, "").toUpperCase()) {
    case "TRACE":
    case "DEBUG":
      return 8;
    case "INFO":
      return 10;
    case "WARN":
    case "WARNING":
      return 3;
    case "ERROR":
    case "FATAL":
    case "CRITICAL":
      return 9;
    default:
      return 7;
  }
}

function valueFg(key: string, value: string): number | null {
  if (isLevelKey(key)) {
    return levelFg(value);
  }
  if (isTimeKey(key)) {
    return 6;
  }
  const lower = key.toLowerCase();
  if (lower === "method" || lower === "http_method" || lower === "http-method") {
    return 5;
  }
  if (lower === "uri" || lower === "url" || lower === "path") {
    return 6;
  }
  if (lower === "status" || lower === "statuscode" || lower === "status_code") {
    return statusFg(value);
  }
  if (/ms$|elapsed|duration|latency/i.test(key)) {
    return 3;
  }
  if (value.startsWith('"') || value.startsWith("'")) {
    return 2;
  }
  if (/^-?\d/.test(value)) {
    return 3;
  }
  return null;
}

function statusFg(value: string): number {
  const code = Number.parseInt(value, 10);
  if (code >= 500) {
    return 9;
  }
  if (code >= 400) {
    return 3;
  }
  if (code >= 300) {
    return 6;
  }
  if (code >= 200) {
    return 10;
  }
  return 3;
}
