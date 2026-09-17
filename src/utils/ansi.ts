/** One styled run of text produced by the ANSI parser. */
export interface AnsiSegment {
  text: string;
  bold: boolean;
  dim: boolean;
  italic: boolean;
  underline: boolean;
  /** CSS color, or null for the inherited foreground. */
  color: string | null;
  /** CSS background color, or null for none. */
  background: string | null;
}

interface SgrState {
  bold: boolean;
  dim: boolean;
  italic: boolean;
  underline: boolean;
  inverse: boolean;
  color: string | null;
  background: string | null;
}

const BASIC_COLORS = [
  "#2e3440",
  "#c0392b",
  "#1f9d55",
  "#b7791f",
  "#2b6cb0",
  "#805ad5",
  "#2c7a7b",
  "#cbd5e0",
];

const BRIGHT_COLORS = [
  "#68748c",
  "#f56565",
  "#48bb78",
  "#ecc94b",
  "#63b3ed",
  "#b794f4",
  "#4fd1c5",
  "#f7fafc",
];

/** ANSI escape sequences: SGR plus anything else we simply drop. */
const ESCAPE_PATTERN =
  // eslint-disable-next-line no-control-regex
  /\u001b(?:\[[0-9;?]*[ -/]*[@-~]|\][^\u0007\u001b]*(?:\u0007|\u001b\\)?|[@-Z\\-_])/g;

function initialState(): SgrState {
  return {
    bold: false,
    dim: false,
    italic: false,
    underline: false,
    inverse: false,
    color: null,
    background: null,
  };
}

function cube256(index: number): string {
  if (index < 16) {
    return (index < 8 ? BASIC_COLORS[index] : BRIGHT_COLORS[index - 8]) ?? "#cbd5e0";
  }
  if (index >= 232) {
    const level = 8 + (index - 232) * 10;
    return `rgb(${level}, ${level}, ${level})`;
  }
  const offset = index - 16;
  const steps = [0, 95, 135, 175, 215, 255];
  const red = steps[Math.floor(offset / 36) % 6] ?? 0;
  const green = steps[Math.floor(offset / 6) % 6] ?? 0;
  const blue = steps[offset % 6] ?? 0;
  return `rgb(${red}, ${green}, ${blue})`;
}

function applyExtended(parameters: number[], index: number): { color: string; next: number } {
  const mode = parameters[index + 1];
  if (mode === 5) {
    const value = parameters[index + 2] ?? 0;
    return { color: cube256(value), next: index + 2 };
  }
  if (mode === 2) {
    const red = parameters[index + 2] ?? 0;
    const green = parameters[index + 3] ?? 0;
    const blue = parameters[index + 4] ?? 0;
    return { color: `rgb(${red}, ${green}, ${blue})`, next: index + 4 };
  }
  return { color: "", next: index + 1 };
}

function applySgr(state: SgrState, parameters: number[]): void {
  if (parameters.length === 0) {
    Object.assign(state, initialState());
    return;
  }
  for (let index = 0; index < parameters.length; index += 1) {
    const code = parameters[index] ?? 0;
    if (code === 0) {
      Object.assign(state, initialState());
    } else if (code === 1) {
      state.bold = true;
    } else if (code === 2) {
      state.dim = true;
    } else if (code === 3) {
      state.italic = true;
    } else if (code === 4) {
      state.underline = true;
    } else if (code === 7) {
      state.inverse = true;
    } else if (code === 22) {
      state.bold = false;
      state.dim = false;
    } else if (code === 23) {
      state.italic = false;
    } else if (code === 24) {
      state.underline = false;
    } else if (code === 27) {
      state.inverse = false;
    } else if (code >= 30 && code <= 37) {
      state.color = BASIC_COLORS[code - 30] ?? null;
    } else if (code === 38) {
      const extended = applyExtended(parameters, index);
      state.color = extended.color === "" ? state.color : extended.color;
      index = extended.next;
    } else if (code === 39) {
      state.color = null;
    } else if (code >= 40 && code <= 47) {
      state.background = BASIC_COLORS[code - 40] ?? null;
    } else if (code === 48) {
      const extended = applyExtended(parameters, index);
      state.background = extended.color === "" ? state.background : extended.color;
      index = extended.next;
    } else if (code === 49) {
      state.background = null;
    } else if (code >= 90 && code <= 97) {
      state.color = BRIGHT_COLORS[code - 90] ?? null;
    } else if (code >= 100 && code <= 107) {
      state.background = BRIGHT_COLORS[code - 100] ?? null;
    }
  }
}

function push(segments: AnsiSegment[], state: SgrState, text: string): void {
  if (text === "") {
    return;
  }
  const color = state.inverse ? (state.background ?? "#0d121b") : state.color;
  const background = state.inverse ? (state.color ?? "#cbd5e0") : state.background;
  segments.push({
    text,
    bold: state.bold,
    dim: state.dim,
    italic: state.italic,
    underline: state.underline,
    color,
    background,
  });
}

/**
 * Splits one log line into styled segments.
 *
 * Text is returned as data, never HTML, so log content can never inject markup.
 */
export function parseAnsi(line: string): AnsiSegment[] {
  const segments: AnsiSegment[] = [];
  const state = initialState();
  let cursor = 0;

  ESCAPE_PATTERN.lastIndex = 0;
  let match = ESCAPE_PATTERN.exec(line);
  while (match !== null) {
    push(segments, state, line.slice(cursor, match.index));
    const sequence = match[0];
    if (sequence.endsWith("m") && sequence.startsWith("\u001b[")) {
      const body = sequence.slice(2, -1);
      const parameters = body
        .split(";")
        .map((part) => (part === "" ? 0 : Number.parseInt(part, 10)))
        .filter((value) => Number.isFinite(value));
      applySgr(state, parameters);
    }
    cursor = match.index + sequence.length;
    match = ESCAPE_PATTERN.exec(line);
  }
  push(segments, state, line.slice(cursor));

  if (segments.length === 0) {
    push(segments, state, "");
    return [];
  }
  return segments;
}

/** Removes every escape sequence, for search and copy operations. */
export function stripAnsi(line: string): string {
  return line.replace(ESCAPE_PATTERN, "");
}

const decoder = new TextDecoder();

/**
 * True when a PTY chunk contains text a person would see, not just
 * cursor-position queries and other hidden VT chatter.
 */
export function hasVisibleTerminalOutput(bytes: Uint8Array): boolean {
  if (bytes.length === 0) {
    return false;
  }
  return stripAnsi(decoder.decode(bytes)).trim().length > 0;
}
