/** xterm colours for local and SSH terminals. GUI-only; the daemon never sees this. */

export interface TerminalPalette {
  background: string;
  foreground: string;
  cursor: string;
  cursorAccent: string;
  selectionBackground: string;
  black: string;
  red: string;
  green: string;
  yellow: string;
  blue: string;
  magenta: string;
  cyan: string;
  white: string;
  brightBlack: string;
  brightRed: string;
  brightGreen: string;
  brightYellow: string;
  brightBlue: string;
  brightMagenta: string;
  brightCyan: string;
  brightWhite: string;
}

export const TERMINAL_SCHEME_IDS = [
  "app",
  "tango",
  "campbell",
  "powershell",
  "one-dark",
  "one-light",
  "solarized-dark",
  "solarized-light",
  "dracula",
  "nord",
  "gruvbox-dark",
  "tokyo-night",
  "vintage",
  "custom",
] as const;

export type TerminalSchemeId = (typeof TERMINAL_SCHEME_IDS)[number];

export interface TerminalPaletteSettings {
  scheme: TerminalSchemeId;
  custom: TerminalPalette | null;
  /** Paint `tail` / structured logs with the 16 ANSI slots of this scheme. */
  colorizeLogs: boolean;
}

/** Local PowerShell vs remote SSH; each workspace keeps its own scheme. */
export type TerminalPaletteScope = "local" | "remote";

export interface TerminalPalettesState {
  local: TerminalPaletteSettings;
  remote: TerminalPaletteSettings;
}

export const TERMINAL_PALETTE_STORAGE_KEY = "console.terminal.palette";

export const DEFAULT_TERMINAL_PALETTE_SETTINGS: TerminalPaletteSettings = {
  scheme: "app",
  custom: null,
  colorizeLogs: true,
};

export const DEFAULT_TERMINAL_PALETTES_STATE: TerminalPalettesState = {
  local: { scheme: "app", custom: null, colorizeLogs: true },
  remote: { scheme: "app", custom: null, colorizeLogs: true },
};

export function clonePaletteSettings(settings: TerminalPaletteSettings): TerminalPaletteSettings {
  return {
    scheme: settings.scheme,
    custom: settings.custom === null ? null : { ...settings.custom },
    colorizeLogs: settings.colorizeLogs !== false,
  };
}

export const PALETTE_COLOR_KEYS = [
  "background",
  "foreground",
  "cursor",
  "cursorAccent",
  "selectionBackground",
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

export const CHROME_COLOR_FIELDS: ReadonlyArray<{ key: keyof TerminalPalette; label: string }> = [
  { key: "background", label: "背景" },
  { key: "foreground", label: "前景" },
  { key: "cursor", label: "光标" },
  { key: "cursorAccent", label: "光标文字" },
  { key: "selectionBackground", label: "选区" },
];

export const ANSI_COLOR_FIELDS: ReadonlyArray<{ key: keyof TerminalPalette; label: string }> = [
  { key: "black", label: "黑" },
  { key: "red", label: "红" },
  { key: "green", label: "绿" },
  { key: "yellow", label: "黄" },
  { key: "blue", label: "蓝" },
  { key: "magenta", label: "品红" },
  { key: "cyan", label: "青" },
  { key: "white", label: "白" },
  { key: "brightBlack", label: "亮黑" },
  { key: "brightRed", label: "亮红" },
  { key: "brightGreen", label: "亮绿" },
  { key: "brightYellow", label: "亮黄" },
  { key: "brightBlue", label: "亮蓝" },
  { key: "brightMagenta", label: "亮品红" },
  { key: "brightCyan", label: "亮青" },
  { key: "brightWhite", label: "亮白" },
];

export interface TerminalSchemeOption {
  id: TerminalSchemeId;
  label: string;
  hint: string;
}

export const TERMINAL_SCHEME_OPTIONS: ReadonlyArray<TerminalSchemeOption> = [
  { id: "app", label: "跟随界面", hint: "跟着应用浅色 / 深色走" },
  { id: "tango", label: "Linux", hint: "Ubuntu MOTD / GNOME" },
  { id: "campbell", label: "Campbell", hint: "Windows 控制台" },
  { id: "powershell", label: "PowerShell 蓝", hint: "经典蓝底" },
  { id: "one-dark", label: "One Dark", hint: "Atom / VS Code" },
  { id: "one-light", label: "One Light", hint: "浅色编辑器" },
  { id: "solarized-dark", label: "Solarized Dark", hint: "低对比深色" },
  { id: "solarized-light", label: "Solarized Light", hint: "低对比浅色" },
  { id: "dracula", label: "Dracula", hint: "紫调深色" },
  { id: "nord", label: "Nord", hint: "北极冷色" },
  { id: "gruvbox-dark", label: "Gruvbox", hint: "暖色复古" },
  { id: "tokyo-night", label: "Tokyo Night", hint: "夜间蓝紫" },
  { id: "vintage", label: "Vintage", hint: "DOS 绿黑" },
  { id: "custom", label: "自定义", hint: "微调当前方案" },
];

const HEX = /^#[0-9A-Fa-f]{6}$/;

/** GNOME / xterm Tango — the 16 colours Ubuntu MOTD actually paints. */
const TANGO_ANSI = {
  black: "#2E3436",
  red: "#CC0000",
  green: "#4E9A06",
  yellow: "#C4A000",
  blue: "#3465A4",
  magenta: "#75507B",
  cyan: "#06989A",
  white: "#D3D7CF",
  brightBlack: "#555753",
  brightRed: "#EF2929",
  brightGreen: "#8AE234",
  brightYellow: "#FCE94F",
  brightBlue: "#729FCF",
  brightMagenta: "#AD7FA8",
  brightCyan: "#34E2E2",
  brightWhite: "#EEEEEC",
} as const;

const LIGHT_APP_FALLBACK: TerminalPalette = makePalette({
  bg: "#F6F7FA",
  fg: "#1F2937",
  cursor: "#E85D3F",
  cursorAccent: "#F6F7FA",
  selection: "#FBE6E0",
  ...TANGO_ANSI,
});

const DARK_APP_FALLBACK: TerminalPalette = makePalette({
  bg: "#0A0E14",
  fg: "#DCE3EE",
  cursor: "#FF7A5C",
  cursorAccent: "#0A0E14",
  selection: "#3A241F",
  ...TANGO_ANSI,
});

interface PaletteSeed {
  bg: string;
  fg: string;
  cursor?: string;
  cursorAccent?: string;
  selection?: string;
  black: string;
  red: string;
  green: string;
  yellow: string;
  blue: string;
  magenta: string;
  cyan: string;
  white: string;
  brightBlack: string;
  brightRed: string;
  brightGreen: string;
  brightYellow: string;
  brightBlue: string;
  brightMagenta: string;
  brightCyan: string;
  brightWhite: string;
}

function makePalette(seed: PaletteSeed): TerminalPalette {
  return {
    background: seed.bg,
    foreground: seed.fg,
    cursor: seed.cursor ?? seed.fg,
    cursorAccent: seed.cursorAccent ?? seed.bg,
    selectionBackground: seed.selection ?? "#264F78",
    black: seed.black,
    red: seed.red,
    green: seed.green,
    yellow: seed.yellow,
    blue: seed.blue,
    magenta: seed.magenta,
    cyan: seed.cyan,
    white: seed.white,
    brightBlack: seed.brightBlack,
    brightRed: seed.brightRed,
    brightGreen: seed.brightGreen,
    brightYellow: seed.brightYellow,
    brightBlue: seed.brightBlue,
    brightMagenta: seed.brightMagenta,
    brightCyan: seed.brightCyan,
    brightWhite: seed.brightWhite,
  };
}

/** Named schemes, Windows Terminal colours where they exist. */
export const NAMED_PALETTES: Record<Exclude<TerminalSchemeId, "app" | "custom">, TerminalPalette> = {
  tango: makePalette({
    bg: "#0A0E14",
    fg: "#DCE3EE",
    cursor: "#FF7A5C",
    cursorAccent: "#0A0E14",
    selection: "#3A241F",
    ...TANGO_ANSI,
  }),
  campbell: makePalette({
    bg: "#0C0C0C",
    fg: "#CCCCCC",
    cursor: "#FFFFFF",
    black: "#0C0C0C",
    red: "#C50F1F",
    green: "#13A10E",
    yellow: "#C19C00",
    blue: "#0037DA",
    magenta: "#881798",
    cyan: "#3A96DD",
    white: "#CCCCCC",
    brightBlack: "#767676",
    brightRed: "#E74856",
    brightGreen: "#16C60C",
    brightYellow: "#F9F1A5",
    brightBlue: "#3B78FF",
    brightMagenta: "#B4009E",
    brightCyan: "#61D6D6",
    brightWhite: "#F2F2F2",
  }),
  powershell: makePalette({
    bg: "#012456",
    fg: "#CCCCCC",
    cursor: "#FFFFFF",
    black: "#0C0C0C",
    red: "#C50F1F",
    green: "#13A10E",
    yellow: "#C19C00",
    blue: "#0037DA",
    magenta: "#881798",
    cyan: "#3A96DD",
    white: "#CCCCCC",
    brightBlack: "#767676",
    brightRed: "#E74856",
    brightGreen: "#16C60C",
    brightYellow: "#F9F1A5",
    brightBlue: "#3B78FF",
    brightMagenta: "#B4009E",
    brightCyan: "#61D6D6",
    brightWhite: "#F2F2F2",
  }),
  "one-dark": makePalette({
    bg: "#282C34",
    fg: "#DCDFE4",
    cursor: "#DCDFE4",
    selection: "#3E4451",
    black: "#282C34",
    red: "#E06C75",
    green: "#98C379",
    yellow: "#E5C07B",
    blue: "#61AFEF",
    magenta: "#C678DD",
    cyan: "#56B6C2",
    white: "#DCDFE4",
    brightBlack: "#5A6374",
    brightRed: "#E06C75",
    brightGreen: "#98C379",
    brightYellow: "#E5C07B",
    brightBlue: "#61AFEF",
    brightMagenta: "#C678DD",
    brightCyan: "#56B6C2",
    brightWhite: "#FFFFFF",
  }),
  "one-light": makePalette({
    bg: "#FAFAFA",
    fg: "#383A42",
    cursor: "#383A42",
    selection: "#E5E5E6",
    black: "#383A42",
    red: "#E45649",
    green: "#50A14F",
    yellow: "#C18401",
    blue: "#0184BC",
    magenta: "#A626A4",
    cyan: "#0997B3",
    white: "#A0A1A7",
    brightBlack: "#4F525D",
    brightRed: "#E06C75",
    brightGreen: "#98C379",
    brightYellow: "#E5C07B",
    brightBlue: "#61AFEF",
    brightMagenta: "#C678DD",
    brightCyan: "#56B6C2",
    brightWhite: "#FFFFFF",
  }),
  "solarized-dark": makePalette({
    bg: "#002B36",
    fg: "#839496",
    cursor: "#839496",
    selection: "#073642",
    black: "#073642",
    red: "#DC322F",
    green: "#859900",
    yellow: "#B58900",
    blue: "#268BD2",
    magenta: "#D33682",
    cyan: "#2AA198",
    white: "#EEE8D5",
    brightBlack: "#002B36",
    brightRed: "#CB4B16",
    brightGreen: "#586E75",
    brightYellow: "#657B83",
    brightBlue: "#839496",
    brightMagenta: "#6C71C4",
    brightCyan: "#93A1A1",
    brightWhite: "#FDF6E3",
  }),
  "solarized-light": makePalette({
    bg: "#FDF6E3",
    fg: "#657B83",
    cursor: "#657B83",
    selection: "#EEE8D5",
    black: "#073642",
    red: "#DC322F",
    green: "#859900",
    yellow: "#B58900",
    blue: "#268BD2",
    magenta: "#D33682",
    cyan: "#2AA198",
    white: "#EEE8D5",
    brightBlack: "#002B36",
    brightRed: "#CB4B16",
    brightGreen: "#586E75",
    brightYellow: "#657B83",
    brightBlue: "#839496",
    brightMagenta: "#6C71C4",
    brightCyan: "#93A1A1",
    brightWhite: "#FDF6E3",
  }),
  dracula: makePalette({
    bg: "#282A36",
    fg: "#F8F8F2",
    cursor: "#F8F8F2",
    selection: "#44475A",
    black: "#21222C",
    red: "#FF5555",
    green: "#50FA7B",
    yellow: "#F1FA8C",
    blue: "#BD93F9",
    magenta: "#FF79C6",
    cyan: "#8BE9FD",
    white: "#F8F8F2",
    brightBlack: "#6272A4",
    brightRed: "#FF6E6E",
    brightGreen: "#69FF94",
    brightYellow: "#FFFFA5",
    brightBlue: "#D6ACFF",
    brightMagenta: "#FF92DF",
    brightCyan: "#A4FFFF",
    brightWhite: "#FFFFFF",
  }),
  nord: makePalette({
    bg: "#2E3440",
    fg: "#D8DEE9",
    cursor: "#D8DEE9",
    selection: "#434C5E",
    black: "#3B4252",
    red: "#BF616A",
    green: "#A3BE8C",
    yellow: "#EBCB8B",
    blue: "#81A1C1",
    magenta: "#B48EAD",
    cyan: "#88C0D0",
    white: "#E5E9F0",
    brightBlack: "#4C566A",
    brightRed: "#BF616A",
    brightGreen: "#A3BE8C",
    brightYellow: "#EBCB8B",
    brightBlue: "#81A1C1",
    brightMagenta: "#B48EAD",
    brightCyan: "#8FBCBB",
    brightWhite: "#ECEFF4",
  }),
  "gruvbox-dark": makePalette({
    bg: "#282828",
    fg: "#EBDBB2",
    cursor: "#EBDBB2",
    selection: "#3C3836",
    black: "#282828",
    red: "#CC241D",
    green: "#98971A",
    yellow: "#D79921",
    blue: "#458588",
    magenta: "#B16286",
    cyan: "#689D6A",
    white: "#A89984",
    brightBlack: "#928374",
    brightRed: "#FB4934",
    brightGreen: "#B8BB26",
    brightYellow: "#FABD2F",
    brightBlue: "#83A598",
    brightMagenta: "#D3869B",
    brightCyan: "#8EC07C",
    brightWhite: "#EBDBB2",
  }),
  "tokyo-night": makePalette({
    bg: "#1A1B26",
    fg: "#C0CAF5",
    cursor: "#C0CAF5",
    selection: "#28344A",
    black: "#15161E",
    red: "#F7768E",
    green: "#9ECE6A",
    yellow: "#E0AF68",
    blue: "#7AA2F7",
    magenta: "#BB9AF7",
    cyan: "#7DCFFF",
    white: "#A9B1D6",
    brightBlack: "#414868",
    brightRed: "#F7768E",
    brightGreen: "#9ECE6A",
    brightYellow: "#E0AF68",
    brightBlue: "#7AA2F7",
    brightMagenta: "#BB9AF7",
    brightCyan: "#7DCFFF",
    brightWhite: "#C0CAF5",
  }),
  vintage: makePalette({
    bg: "#000000",
    fg: "#C0C0C0",
    cursor: "#C0C0C0",
    selection: "#404040",
    black: "#000000",
    red: "#800000",
    green: "#008000",
    yellow: "#808000",
    blue: "#000080",
    magenta: "#800080",
    cyan: "#008080",
    white: "#C0C0C0",
    brightBlack: "#808080",
    brightRed: "#FF0000",
    brightGreen: "#00FF00",
    brightYellow: "#FFFF00",
    brightBlue: "#0000FF",
    brightMagenta: "#FF00FF",
    brightCyan: "#00FFFF",
    brightWhite: "#FFFFFF",
  }),
};

export function isTerminalSchemeId(value: unknown): value is TerminalSchemeId {
  return typeof value === "string" && (TERMINAL_SCHEME_IDS as readonly string[]).includes(value);
}

export function isHexColor(value: unknown): value is string {
  return typeof value === "string" && HEX.test(value);
}

export function normalizeHex(value: string): string {
  return value.toUpperCase();
}

export function parsePalette(raw: unknown, fallback: TerminalPalette): TerminalPalette {
  const source = raw !== null && typeof raw === "object" ? (raw as Record<string, unknown>) : {};
  const next = { ...fallback };
  for (const key of PALETTE_COLOR_KEYS) {
    const value = source[key];
    if (isHexColor(value)) {
      next[key] = normalizeHex(value);
    }
  }
  return next;
}

export function parseTerminalPaletteSettings(raw: unknown): TerminalPaletteSettings {
  const source = raw !== null && typeof raw === "object" ? (raw as Record<string, unknown>) : {};
  const scheme = isTerminalSchemeId(source.scheme) ? source.scheme : "app";
  const custom =
    source.custom === null || source.custom === undefined
      ? null
      : parsePalette(source.custom, NAMED_PALETTES.campbell);
  return { scheme, custom, colorizeLogs: source.colorizeLogs !== false };
}

/**
 * Reads the stored palettes. A legacy `{ scheme, custom }` blob is copied into
 * both scopes so an existing choice is not lost, then they can diverge.
 */
export function parseTerminalPalettesState(raw: unknown): TerminalPalettesState {
  const source = raw !== null && typeof raw === "object" ? (raw as Record<string, unknown>) : {};
  if ("local" in source || "remote" in source) {
    return {
      local: parseTerminalPaletteSettings(source["local"]),
      remote: parseTerminalPaletteSettings(source["remote"]),
    };
  }
  const shared = parseTerminalPaletteSettings(source);
  return {
    local: clonePaletteSettings(shared),
    remote: clonePaletteSettings(shared),
  };
}

export function schemeLabel(id: TerminalSchemeId): string {
  return TERMINAL_SCHEME_OPTIONS.find((option) => option.id === id)?.label ?? id;
}

export function paletteSummary(
  settings: Pick<TerminalPaletteSettings, "scheme" | "custom">,
): string {
  return schemeLabel(settings.scheme);
}

export interface ResolvePaletteOptions {
  cssVar: (name: string) => string;
  appTheme: "light" | "dark";
}

/** Turns a CSS color into `#RRGGBB`. Alpha colours fall back — colour inputs cannot store them. */
export function cssColorToHex(value: string, fallback: string): string {
  const trimmed = value.trim();
  if (trimmed === "") {
    return fallback;
  }
  if (HEX.test(trimmed)) {
    return normalizeHex(trimmed);
  }
  const rgb = trimmed.match(
    /^rgba?\(\s*([\d.]+)\s*[, ]\s*([\d.]+)\s*[, ]\s*([\d.]+)(?:\s*[,/]\s*([\d.]+%?))?\s*\)$/i,
  );
  if (rgb === null) {
    return fallback;
  }
  if (rgb[4] !== undefined) {
    const raw = rgb[4];
    const alpha = raw.endsWith("%") ? Number(raw.slice(0, -1)) / 100 : Number(raw);
    if (!Number.isFinite(alpha) || alpha < 1) {
      return fallback;
    }
  }
  const channels = [rgb[1], rgb[2], rgb[3]].map((part) => {
    const n = Math.max(0, Math.min(255, Math.round(Number(part))));
    return n.toString(16).padStart(2, "0");
  });
  return `#${channels.join("").toUpperCase()}`;
}

function cssOr(read: (name: string) => string, name: string, fallback: string): string {
  return cssColorToHex(read(name), fallback);
}

/** App-token palette so "跟随界面" still has a usable 16-colour ANSI set. */
export function appPalette(options: ResolvePaletteOptions): TerminalPalette {
  const fallback = options.appTheme === "dark" ? DARK_APP_FALLBACK : LIGHT_APP_FALLBACK;
  return {
    background: cssOr(options.cssVar, "--surface-code", fallback.background),
    foreground: cssOr(options.cssVar, "--text-default", fallback.foreground),
    cursor: cssOr(options.cssVar, "--accent", fallback.cursor),
    cursorAccent: cssOr(options.cssVar, "--surface-code", fallback.cursorAccent),
    selectionBackground: cssOr(options.cssVar, "--accent-soft", fallback.selectionBackground),
    black: fallback.black,
    red: fallback.red,
    green: fallback.green,
    yellow: fallback.yellow,
    blue: fallback.blue,
    magenta: fallback.magenta,
    cyan: fallback.cyan,
    white: fallback.white,
    brightBlack: fallback.brightBlack,
    brightRed: fallback.brightRed,
    brightGreen: fallback.brightGreen,
    brightYellow: fallback.brightYellow,
    brightBlue: fallback.brightBlue,
    brightMagenta: fallback.brightMagenta,
    brightCyan: fallback.brightCyan,
    brightWhite: fallback.brightWhite,
  };
}

export function namedPalette(id: Exclude<TerminalSchemeId, "app" | "custom">): TerminalPalette {
  return NAMED_PALETTES[id];
}

export function resolvePalette(
  settings: Pick<TerminalPaletteSettings, "scheme" | "custom">,
  options: ResolvePaletteOptions,
): TerminalPalette {
  if (settings.scheme === "custom") {
    return settings.custom ?? appPalette(options);
  }
  if (settings.scheme === "app") {
    return appPalette(options);
  }
  return NAMED_PALETTES[settings.scheme];
}

export function previewSwatches(palette: TerminalPalette): string[] {
  return [
    palette.black,
    palette.red,
    palette.green,
    palette.yellow,
    palette.blue,
    palette.magenta,
    palette.cyan,
    palette.white,
  ];
}

/** Shape xterm's `ITheme` expects; kept free of the xterm import so tests stay cheap. */
export function toXtermTheme(palette: TerminalPalette): Record<string, string> {
  return {
    background: palette.background,
    foreground: palette.foreground,
    cursor: palette.cursor,
    cursorAccent: palette.cursorAccent,
    selectionBackground: palette.selectionBackground,
    black: palette.black,
    red: palette.red,
    green: palette.green,
    yellow: palette.yellow,
    blue: palette.blue,
    magenta: palette.magenta,
    cyan: palette.cyan,
    white: palette.white,
    brightBlack: palette.brightBlack,
    brightRed: palette.brightRed,
    brightGreen: palette.brightGreen,
    brightYellow: palette.brightYellow,
    brightBlue: palette.brightBlue,
    brightMagenta: palette.brightMagenta,
    brightCyan: palette.brightCyan,
    brightWhite: palette.brightWhite,
  };
}

/** Minimal xterm surface so palette tests do not import the renderer. */
export interface XtermThemeTarget {
  rows: number;
  options: { theme?: unknown };
  refresh: (start: number, end: number) => void;
}

/**
 * Pushes a palette into a live xterm and redraws. Named schemes return a
 * stable object from `resolvePalette`, so callers must assign a fresh theme
 * (this helper always clones via `toXtermTheme`) or xterm skips the update.
 */
export function applyXtermTheme(
  terminal: XtermThemeTarget,
  palette: TerminalPalette,
  extras: { background?: string } = {},
): void {
  const theme = toXtermTheme(palette);
  if (extras.background !== undefined) {
    theme.background = extras.background;
  }
  terminal.options.theme = theme;
  const last = Math.max(0, terminal.rows - 1);
  terminal.refresh(0, last);
}
