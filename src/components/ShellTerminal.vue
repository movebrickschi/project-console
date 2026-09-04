<script setup lang="ts">
import { onBeforeUnmount, onMounted, ref, watch } from "vue";

import { FitAddon } from "@xterm/addon-fit";
import { Terminal } from "@xterm/xterm";
import "@xterm/xterm/css/xterm.css";
import "../styles/xterm-palette.css";

import type { ShellSessionInfo } from "../api/generated";
import { readCssVar, useXtermPalette } from "../composables/xtermPalette";
import { LogColorizeStream } from "../utils/logColorize";
import { toXtermTheme } from "../utils/terminalPalette";
import { useShellSessionsStore } from "../stores/shellSessions";
import { useTerminalPaletteStore } from "../stores/terminalPalette";
import { useTerminalShortcutsStore } from "../stores/terminalShortcuts";
import { useUiStore } from "../stores/ui";
import { readClipboard, writeClipboard } from "../utils/clipboard";
import { bindTerminalShortcuts } from "../utils/terminalShortcuts";

const RESIZE_DEBOUNCE_MS = 150;

const props = defineProps<{ session: ShellSessionInfo; active: boolean }>();

const shellSessions = useShellSessionsStore();
const palettes = useTerminalPaletteStore();
const shortcuts = useTerminalShortcutsStore();
const ui = useUiStore();

const container = ref<HTMLElement | null>(null);

let terminal: Terminal | null = null;
let fit: FitAddon | null = null;
let disposeSink: (() => void) | null = null;
let disposeShortcuts: (() => void) | null = null;
let colorizer: LogColorizeStream | null = null;
let observer: ResizeObserver | null = null;
let resizeTimer: number | null = null;

const { paletteStyle, paint, resolvedPalette } = useXtermPalette({
  scope: "local",
  getTerminal: () => terminal,
  getHost: () => container.value,
});

function syncSize(): void {
  if (terminal === null || fit === null || !props.active) {
    return;
  }
  fit.fit();
  if (resizeTimer !== null) {
    window.clearTimeout(resizeTimer);
  }
  resizeTimer = window.setTimeout(() => {
    resizeTimer = null;
    if (terminal !== null) {
      void shellSessions.resize(props.session.id, terminal.cols, terminal.rows);
    }
  }, RESIZE_DEBOUNCE_MS);
}

onMounted(() => {
  const host = container.value;
  if (host === null) {
    return;
  }
  terminal = new Terminal({
    fontFamily: readCssVar("--font-mono"),
    fontSize: 13,
    letterSpacing: 0,
    scrollback: 5_000,
    rightClickSelectsWord: false,
    theme: toXtermTheme(resolvedPalette.value),
  });
  fit = new FitAddon();
  terminal.loadAddon(fit);
  terminal.open(host);
  paint();
  disposeShortcuts = bindTerminalShortcuts(terminal, host, {
    settings: () => shortcuts.settings,
    writeClipboard,
    readClipboard,
    onPasteFailed: () => ui.notify("info", "剪贴板里没有可粘贴的文本"),
  });
  syncSize();
  colorizer = new LogColorizeStream(
    (data) => {
      terminal?.write(data);
    },
    { enabled: () => palettes.settingsOf("local").colorizeLogs !== false },
  );
  disposeSink = shellSessions.registerSink(props.session.id, (bytes) => {
    colorizer?.writeBytes(bytes);
  });
  terminal.onData((data) => {
    void shellSessions.sendInput(props.session.id, data);
  });
  observer = new ResizeObserver(() => syncSize());
  observer.observe(host);
  if (props.active) {
    terminal.focus();
  }
});

watch(
  () => props.active,
  (active) => {
    if (active) {
      syncSize();
      terminal?.focus();
    }
  },
);

onBeforeUnmount(() => {
  if (resizeTimer !== null) {
    window.clearTimeout(resizeTimer);
  }
  observer?.disconnect();
  disposeShortcuts?.();
  disposeSink?.();
  colorizer?.dispose();
  colorizer = null;
  terminal?.dispose();
  terminal = null;
});
</script>

<template>
  <div
    ref="container"
    class="terminal-host"
    :style="paletteStyle"
  ></div>
</template>

<style scoped>
.terminal-host {
  height: 100%;
  min-height: 0;
  padding: var(--space-2) var(--space-3);
  background: var(--xt-bg, var(--surface-code));
  color: var(--xt-fg, var(--text-default));
}

.terminal-host :deep(.xterm) {
  height: 100%;
  color: var(--xt-fg);
  background-color: var(--xt-bg);
}

.terminal-host :deep(.xterm-viewport),
.terminal-host :deep(.xterm-scrollable-element),
.terminal-host :deep(.xterm-screen) {
  background-color: var(--xt-bg) !important;
}

.terminal-host :deep(.xterm-rows) {
  color: var(--xt-fg) !important;
}

.terminal-host :deep(.xterm-cursor-block) {
  background-color: var(--xt-cursor) !important;
  color: var(--xt-bg) !important;
}
</style>
