<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch } from "vue";

import { FitAddon } from "@xterm/addon-fit";
import { Terminal } from "@xterm/xterm";
import "@xterm/xterm/css/xterm.css";
import "../styles/xterm-palette.css";

import type { SshSessionInfo } from "../api/generated";
import { readLocalImage } from "../api/client";
import { readCssVar, useXtermPalette } from "../composables/xtermPalette";
import { toXtermTheme } from "../utils/terminalPalette";
import { useSettingsStore } from "../stores/settings";
import { useSshSessionsStore } from "../stores/sshSessions";
import { useTerminalShortcutsStore } from "../stores/terminalShortcuts";
import { useUiStore } from "../stores/ui";
import { readClipboard, writeClipboard } from "../utils/clipboard";
import { bindTerminalShortcuts } from "../utils/terminalShortcuts";

const RESIZE_DEBOUNCE_MS = 150;

const props = defineProps<{ session: SshSessionInfo; active: boolean }>();

const sshSessions = useSshSessionsStore();
const shortcuts = useTerminalShortcutsStore();
const settings = useSettingsStore();
const ui = useUiStore();
const backgroundUrl = ref<string | null>(null);

const container = ref<HTMLElement | null>(null);

let terminal: Terminal | null = null;
let fit: FitAddon | null = null;
let disposeSink: (() => void) | null = null;
let disposeShortcuts: (() => void) | null = null;
let observer: ResizeObserver | null = null;
let resizeTimer: number | null = null;

const { paletteStyle, paint, resolvedPalette } = useXtermPalette({
  scope: "remote",
  getTerminal: () => terminal,
  getHost: () => container.value,
  transparentBackground: () => backgroundUrl.value !== null,
});

const hostStyle = computed(() => {
  const path = settings.settings?.terminalBackgroundPath ?? null;
  const opacity = settings.settings?.terminalBackgroundOpacity ?? 22;
  if (backgroundUrl.value === null || path === null) {
    return paletteStyle.value;
  }
  return {
    ...paletteStyle.value,
    "--terminal-bg-image": `url("${backgroundUrl.value}")`,
    "--terminal-bg-veil": String((100 - opacity) / 100),
  };
});

async function loadBackground(path: string | null): Promise<void> {
  if (path === null || path === "") {
    backgroundUrl.value = null;
  } else {
    try {
      backgroundUrl.value = await readLocalImage(path);
    } catch {
      backgroundUrl.value = null;
    }
  }
  if (terminal !== null) {
    terminal.options.allowTransparency = backgroundUrl.value !== null;
  }
  paint();
}

/** Fits the grid to the container and tells the remote PTY, debounced. */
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
      void sshSessions.resize(props.session.id, terminal.cols, terminal.rows);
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
    allowTransparency: backgroundUrl.value !== null,
    rightClickSelectsWord: false,
    theme: toXtermTheme(resolvedPalette.value),
  });
  void loadBackground(settings.settings?.terminalBackgroundPath ?? null);
  fit = new FitAddon();
  terminal.loadAddon(fit);
  terminal.open(host);
  paint();
  disposeShortcuts = bindTerminalShortcuts(terminal, host, {
    settings: () => shortcuts.settings,
    writeClipboard,
    readClipboard,
    onPasteFailed: () => ui.notify("error", "无法读取剪贴板，请检查系统权限"),
  });
  syncSize();

  // Replays daemon-side scrollback, then streams live output.
  disposeSink = sshSessions.registerSink(props.session.id, (bytes) => {
    terminal?.write(bytes);
  });
  terminal.onData((data) => {
    void sshSessions.sendInput(props.session.id, data);
  });
  // 远端 shell 改标题（通常携带当前目录）时记下来，喂给「文件管理」入口。
  terminal.onTitleChange((title) => {
    sshSessions.noteTitle(props.session.id, title);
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
      // The tab was hidden while the layout may have changed under it.
      syncSize();
      terminal?.focus();
    }
  },
);

watch(
  () => settings.settings?.terminalBackgroundPath,
  (path) => {
    void loadBackground(path ?? null);
  },
);

watch(
  () => settings.settings?.terminalBackgroundOpacity,
  () => {
    paint();
  },
);

onBeforeUnmount(() => {
  if (resizeTimer !== null) {
    window.clearTimeout(resizeTimer);
  }
  observer?.disconnect();
  disposeShortcuts?.();
  disposeSink?.();
  terminal?.dispose();
  terminal = null;
});
</script>

<template>
  <div
    ref="container"
    class="terminal-host"
    :class="{ 'terminal-host--backdrop': backgroundUrl !== null }"
    :style="hostStyle"
  ></div>
</template>

<style scoped>
.terminal-host {
  position: relative;
  height: 100%;
  min-height: 0;
  padding: var(--space-2) var(--space-3);
  background: var(--xt-bg, var(--surface-code));
  color: var(--xt-fg, var(--text-default));
}

.terminal-host--backdrop {
  background-image: var(--terminal-bg-image);
  background-size: cover;
  background-position: center;
}

.terminal-host--backdrop::after {
  content: "";
  position: absolute;
  inset: 0;
  background: var(--surface-code);
  opacity: var(--terminal-bg-veil, 0.78);
  pointer-events: none;
}

/* xterm renders its own scrollable viewport inside. */
.terminal-host :deep(.xterm) {
  position: relative;
  z-index: 1;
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

.terminal-host--backdrop :deep(.xterm-viewport),
.terminal-host--backdrop :deep(.xterm-screen) {
  background: transparent !important;
}
</style>
