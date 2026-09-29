import { computed, watch } from "vue";
import type { Terminal } from "@xterm/xterm";

import { useTerminalPaletteStore } from "../stores/terminalPalette";
import { useUiStore } from "../stores/ui";
import {
  applyXtermTheme,
  resolvePalette,
  type TerminalPalette,
  type TerminalPaletteScope,
} from "../utils/terminalPalette";

export function readCssVar(name: string): string {
  return getComputedStyle(document.documentElement).getPropertyValue(name).trim();
}

/**
 * Keeps a live xterm instance in sync with the GUI palette store.
 *
 * Watch the store itself (not `resolvePalette`'s return). Named schemes hand
 * back a stable `NAMED_PALETTES` object, so watching that object identity
 * misses scheme switches.
 */
export const PALETTE_STYLE_ID = "console-terminal-palette";

export function paletteStylesheet(palette: TerminalPalette, background: string): string {
  return [
    `.terminal-host .xterm, .terminal-host .xterm-viewport, .terminal-host .xterm-scrollable-element, .terminal-host .xterm-screen { background-color: ${background} !important; }`,
    `.terminal-host .xterm, .terminal-host .xterm-rows { color: ${palette.foreground} !important; }`,
    `.terminal-host .xterm-cursor-block { background-color: ${palette.cursor} !important; color: ${background} !important; }`,
    `.terminal-host .xterm-fg-0 { color: ${palette.black} !important; }`,
    `.terminal-host .xterm-fg-1 { color: ${palette.red} !important; }`,
    `.terminal-host .xterm-fg-2 { color: ${palette.green} !important; }`,
    `.terminal-host .xterm-fg-3 { color: ${palette.yellow} !important; }`,
    `.terminal-host .xterm-fg-4 { color: ${palette.blue} !important; }`,
    `.terminal-host .xterm-fg-5 { color: ${palette.magenta} !important; }`,
    `.terminal-host .xterm-fg-6 { color: ${palette.cyan} !important; }`,
    `.terminal-host .xterm-fg-7 { color: ${palette.white} !important; }`,
    `.terminal-host .xterm-fg-8 { color: ${palette.brightBlack} !important; }`,
    `.terminal-host .xterm-fg-9 { color: ${palette.brightRed} !important; }`,
    `.terminal-host .xterm-fg-10 { color: ${palette.brightGreen} !important; }`,
    `.terminal-host .xterm-fg-11 { color: ${palette.brightYellow} !important; }`,
    `.terminal-host .xterm-fg-12 { color: ${palette.brightBlue} !important; }`,
    `.terminal-host .xterm-fg-13 { color: ${palette.brightMagenta} !important; }`,
    `.terminal-host .xterm-fg-14 { color: ${palette.brightCyan} !important; }`,
    `.terminal-host .xterm-fg-15 { color: ${palette.brightWhite} !important; }`,
  ].join("\n");
}

export function installPaletteStylesheet(palette: TerminalPalette, background: string): void {
  const css = paletteStylesheet(palette, background);
  let el = document.getElementById(PALETTE_STYLE_ID);
  if (!(el instanceof HTMLStyleElement)) {
    el = document.createElement("style");
    el.id = PALETTE_STYLE_ID;
    document.head.appendChild(el);
  }
  el.textContent = css;
}

const BACKGROUND_LONGHANDS: ReadonlyArray<{
  keys: ReadonlyArray<string>;
  styleProp: "backgroundColor" | "backgroundImage" | "backgroundSize" | "backgroundPosition";
}> = [
  { keys: ["background-color", "backgroundColor", "background"], styleProp: "backgroundColor" },
  { keys: ["backgroundImage", "background-image"], styleProp: "backgroundImage" },
  { keys: ["backgroundSize", "background-size"], styleProp: "backgroundSize" },
  { keys: ["backgroundPosition", "background-position"], styleProp: "backgroundPosition" },
];

export function applyPaletteCss(el: HTMLElement | null, style: Record<string, string>): void {
  if (el === null) {
    return;
  }
  for (const [key, value] of Object.entries(style)) {
    if (key.startsWith("--")) {
      el.style.setProperty(key, value);
    }
  }
  // Longhands only — never assign the `background` shorthand, which would
  // reset background-image (SSH terminal backdrop).
  for (const { keys, styleProp } of BACKGROUND_LONGHANDS) {
    for (const key of keys) {
      const value = style[key];
      if (value !== undefined) {
        el.style[styleProp] = value;
        break;
      }
    }
  }
}

const DOM_TARGETS = [
  ".xterm",
  ".xterm-viewport",
  ".xterm-scrollable-element",
  ".xterm-screen",
  ".xterm-rows",
].join(", ");

/** Inline !important so xterm's own #000 viewport cannot win. */
export function paintPaletteDom(
  root: HTMLElement | null,
  palette: TerminalPalette,
  background: string,
): void {
  if (root === null) {
    return;
  }
  const nodes = [root, ...root.querySelectorAll<HTMLElement>(DOM_TARGETS)];
  for (const el of nodes) {
    el.style.setProperty("background-color", background, "important");
    el.style.setProperty("color", palette.foreground, "important");
  }
}

export function useXtermPalette(options: {
  scope: TerminalPaletteScope;
  getTerminal: () => Terminal | null;
  getHost?: () => HTMLElement | null;
  transparentBackground?: () => boolean;
}) {
  const palettes = useTerminalPaletteStore();
  const ui = useUiStore();
  const settings = computed(() => palettes.settingsOf(options.scope));

  const resolvedPalette = computed(() =>
    resolvePalette(
      { scheme: settings.value.scheme, custom: settings.value.custom },
      {
        cssVar: readCssVar,
        appTheme: ui.resolvedTheme,
      },
    ),
  );

  const paletteStyle = computed(() => {
    const palette = resolvedPalette.value;
    const background =
      options.transparentBackground?.() === true ? "#00000000" : palette.background;
    return paletteHostStyle(palette, background);
  });

  function paint(): void {
    const palette = resolvedPalette.value;
    const background =
      options.transparentBackground?.() === true ? "#00000000" : palette.background;
    installPaletteStylesheet(palette, background);
    const style = paletteStyle.value;
    applyPaletteCss(options.getHost?.() ?? null, style);
    const terminal = options.getTerminal();
    applyPaletteCss(terminal?.element ?? null, style);
    paintPaletteDom(options.getHost?.() ?? terminal?.element ?? null, palette, background);
    if (terminal === null) {
      return;
    }
    applyXtermTheme(
      terminal,
      resolvedPalette.value,
      options.transparentBackground?.() === true ? { background: "#00000000" } : {},
    );
  }

  watch(
    () => settings.value.scheme,
    paint,
    { immediate: true },
  );
  watch(
    () => settings.value.custom,
    paint,
    { deep: true },
  );
  watch(
    () => ui.resolvedTheme,
    paint,
  );
  watch(
    () => options.transparentBackground?.() === true,
    paint,
  );
  watch(paletteStyle, paint);

  return { resolvedPalette, paletteStyle, paint };
}


/**
 * SSH terminal host style when a backdrop image is active.
 * Keeps image/size/position on longhands and tints the veil with the
 * opaque scheme background (paletteStyle itself is transparent).
 */
export function terminalBackdropHostStyle(
  paletteStyle: Record<string, string>,
  options: {
    backgroundUrl: string;
    opacity: number;
    paletteBackground: string;
  },
): Record<string, string> {
  const opacity = Math.max(0, Math.min(100, options.opacity));
  return {
    ...paletteStyle,
    backgroundImage: `url("${options.backgroundUrl}")`,
    backgroundSize: "cover",
    backgroundPosition: "center",
    "--terminal-bg-image": `url("${options.backgroundUrl}")`,
    "--terminal-bg-veil": String((100 - opacity) / 100),
    "--terminal-bg-veil-color": options.paletteBackground,
  };
}

export function paletteHostStyle(
  palette: TerminalPalette,
  background: string,
): Record<string, string> {
  return {
    "background-color": background,
    "--xt-bg": background,
    "--xt-fg": palette.foreground,
    "--xt-cursor": palette.cursor,
    "--xt-black": palette.black,
    "--xt-red": palette.red,
    "--xt-green": palette.green,
    "--xt-yellow": palette.yellow,
    "--xt-blue": palette.blue,
    "--xt-magenta": palette.magenta,
    "--xt-cyan": palette.cyan,
    "--xt-white": palette.white,
    "--xt-bright-black": palette.brightBlack,
    "--xt-bright-red": palette.brightRed,
    "--xt-bright-green": palette.brightGreen,
    "--xt-bright-yellow": palette.brightYellow,
    "--xt-bright-blue": palette.brightBlue,
    "--xt-bright-magenta": palette.brightMagenta,
    "--xt-bright-cyan": palette.brightCyan,
    "--xt-bright-white": palette.brightWhite,
  };
}
