import { describe, expect, it } from "vitest";

import {
  appPalette,
  applyXtermTheme,
  cssColorToHex,
  DEFAULT_TERMINAL_PALETTE_SETTINGS,
  NAMED_PALETTES,
  parsePalette,
  parseTerminalPaletteSettings,
  parseTerminalPalettesState,
  paletteSummary,
  previewSwatches,
  resolvePalette,
  toXtermTheme,
} from "./terminalPalette";

const css: Record<string, string> = {
  "--surface-code": "#0F151F",
  "--text-default": "#E2E8F1",
  "--accent": "#FF7A5C",
  "--accent-soft": "#3A241F",
};

function cssVar(name: string): string {
  return css[name] ?? "";
}

describe("parseTerminalPaletteSettings", () => {
  it("returns the app-follow default for missing or garbage input", () => {
    expect(parseTerminalPaletteSettings(null)).toEqual(DEFAULT_TERMINAL_PALETTE_SETTINGS);
    expect(parseTerminalPaletteSettings("nope")).toEqual(DEFAULT_TERMINAL_PALETTE_SETTINGS);
    expect(parseTerminalPaletteSettings({ scheme: "unknown" })).toEqual({
      scheme: "app",
      custom: null,
      colorizeLogs: true,
    });
  });

  it("keeps a named scheme and a valid custom palette", () => {
    const parsed = parseTerminalPaletteSettings({
      scheme: "campbell",
      custom: { background: "#112233", red: "#ff0000", nope: 1 },
    });
    expect(parsed.scheme).toBe("campbell");
    expect(parsed.custom?.background).toBe("#112233");
    expect(parsed.custom?.red).toBe("#FF0000");
    expect(parsed.custom?.green).toBe(NAMED_PALETTES.campbell.green);
    expect(parsed.colorizeLogs).toBe(true);
  });

  it("keeps an explicit off switch for log colouring", () => {
    expect(parseTerminalPaletteSettings({ scheme: "nord", colorizeLogs: false }).colorizeLogs).toBe(
      false,
    );
  });

  it("copies a legacy shared blob onto both workspaces", () => {
    const parsed = parseTerminalPalettesState({ scheme: "nord", custom: null });
    expect(parsed.local.scheme).toBe("nord");
    expect(parsed.remote.scheme).toBe("nord");
  });

  it("keeps split local and remote blobs independent", () => {
    const parsed = parseTerminalPalettesState({
      local: { scheme: "campbell", custom: null },
      remote: { scheme: "tango", custom: null },
    });
    expect(parsed.local.scheme).toBe("campbell");
    expect(parsed.remote.scheme).toBe("tango");
  });

  it("drops invalid hex instead of crashing", () => {
    const parsed = parsePalette({ background: "red", foreground: "#abc" }, NAMED_PALETTES.nord);
    expect(parsed.background).toBe(NAMED_PALETTES.nord.background);
    expect(parsed.foreground).toBe(NAMED_PALETTES.nord.foreground);
  });
});

describe("resolvePalette", () => {
  it("follows the app tokens when the scheme is app", () => {
    const palette = resolvePalette(
      { scheme: "app", custom: null },
      { cssVar, appTheme: "dark" },
    );
    expect(palette.background).toBe("#0F151F");
    expect(palette.foreground).toBe("#E2E8F1");
    expect(palette.cursor).toBe("#FF7A5C");
    expect(palette.green).toBe("#4E9A06");
    expect(palette.brightGreen).toBe("#8AE234");
    expect(palette.brightCyan).toBe("#34E2E2");
    expect(palette.brightBlue).toBe("#729FCF");
    expect(palette.brightRed).toBe("#EF2929");
  });

  it("falls back to the built-in app palette when tokens are empty", () => {
    const palette = appPalette({ cssVar: () => "", appTheme: "light" });
    expect(palette.background).toBe("#F6F7FA");
    expect(palette.foreground).toBe("#1F2937");
    expect(palette.brightGreen).toBe("#8AE234");
  });

  it("returns a named scheme verbatim", () => {
    expect(
      resolvePalette({ scheme: "powershell", custom: null }, { cssVar, appTheme: "dark" }),
    ).toEqual(NAMED_PALETTES.powershell);
    expect(
      resolvePalette({ scheme: "tango", custom: null }, { cssVar, appTheme: "light" }),
    ).toEqual(NAMED_PALETTES.tango);
  });

  it("uses the custom palette when selected, else the app palette", () => {
    const custom = { ...NAMED_PALETTES.dracula, background: "#111111" };
    expect(
      resolvePalette({ scheme: "custom", custom }, { cssVar, appTheme: "dark" }).background,
    ).toBe("#111111");
    expect(
      resolvePalette({ scheme: "custom", custom: null }, { cssVar, appTheme: "dark" }).background,
    ).toBe("#0F151F");
  });
});

describe("cssColorToHex", () => {
  it("keeps hex, converts rgb, and drops translucent colours", () => {
    expect(cssColorToHex("#abcDEF", "#000000")).toBe("#ABCDEF");
    expect(cssColorToHex("rgb(246, 247, 250)", "#000000")).toBe("#F6F7FA");
    expect(cssColorToHex("rgb(13 18 27)", "#000000")).toBe("#0D121B");
    expect(cssColorToHex("rgba(255, 122, 92, 0.18)", "#3A241F")).toBe("#3A241F");
    expect(cssColorToHex("", "#F6F7FA")).toBe("#F6F7FA");
  });
});

describe("toXtermTheme", () => {
  it("maps every ANSI slot xterm paints", () => {
    const theme = toXtermTheme(NAMED_PALETTES.campbell);
    expect(theme.background).toBe("#0C0C0C");
    expect(theme.magenta).toBe("#881798");
    expect(theme.brightYellow).toBe("#F9F1A5");
    expect(previewSwatches(NAMED_PALETTES.campbell)).toHaveLength(8);
  });

  it("keeps the Linux / Tango MOTD colours", () => {
    const theme = toXtermTheme(NAMED_PALETTES.tango);
    expect(theme.background).toBe("#0A0E14");
    expect(theme.foreground).toBe("#DCE3EE");
    expect(theme.green).toBe("#4E9A06");
    expect(theme.brightGreen).toBe("#8AE234");
    expect(theme.cyan).toBe("#06989A");
    expect(theme.brightCyan).toBe("#34E2E2");
    expect(theme.blue).toBe("#3465A4");
    expect(theme.brightBlue).toBe("#729FCF");
    expect(theme.yellow).toBe("#C4A000");
    expect(theme.brightRed).toBe("#EF2929");
  });
});

describe("applyXtermTheme", () => {
  it("assigns a fresh theme object and redraws the grid", () => {
    const assigned: Array<Record<string, string>> = [];
    const refreshes: Array<[number, number]> = [];
    const terminal = {
      rows: 30,
      options: {
        get theme() {
          return assigned.at(-1) ?? {};
        },
        set theme(value: Record<string, string>) {
          assigned.push(value);
        },
      },
      refresh(start: number, end: number) {
        refreshes.push([start, end]);
      },
    };

    applyXtermTheme(terminal, NAMED_PALETTES.dracula);
    expect(assigned).toHaveLength(1);
    expect(assigned[0]).not.toBe(NAMED_PALETTES.dracula);
    expect(assigned[0]?.background).toBe("#282A36");
    expect(assigned[0]?.green).toBe("#50FA7B");
    expect(refreshes).toEqual([[0, 29]]);

    applyXtermTheme(terminal, NAMED_PALETTES.tango, { background: "#00000000" });
    expect(assigned[1]?.background).toBe("#00000000");
    expect(assigned[1]?.brightCyan).toBe("#34E2E2");
  });
});

describe("paletteSummary", () => {
  it("names the selected scheme for the toolbar", () => {
    expect(paletteSummary({ scheme: "app", custom: null })).toBe("跟随界面");
    expect(paletteSummary({ scheme: "tango", custom: null })).toBe("Linux");
    expect(paletteSummary({ scheme: "powershell", custom: null })).toBe("PowerShell 蓝");
    expect(paletteSummary({ scheme: "custom", custom: NAMED_PALETTES.nord })).toBe("自定义");
  });
});
