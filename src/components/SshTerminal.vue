<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch } from "vue";

import { FitAddon } from "@xterm/addon-fit";
import { SearchAddon } from "@xterm/addon-search";
import { Terminal } from "@xterm/xterm";
import "@xterm/xterm/css/xterm.css";
import "../styles/xterm-palette.css";

import { toDaemonError } from "../api/errors";
import type { SshSessionInfo } from "../api/generated";
import { readLocalImage } from "../api/client";
import { useTerminalComplete } from "../composables/terminalComplete";
import { terminalSearchDecorations, useTerminalFind } from "../composables/terminalFind";
import { createRepaintNudge } from "../composables/terminalRepaint";
import { useTerminalZmodem } from "../composables/terminalZmodem";
import { readCssVar, terminalBackdropHostStyle, useXtermPalette } from "../composables/xtermPalette";
import { LogColorizeStream } from "../utils/logColorize";
import { toXtermTheme } from "../utils/terminalPalette";
import { useSettingsStore } from "../stores/settings";
import { useSshSessionsStore } from "../stores/sshSessions";
import { useTerminalPaletteStore } from "../stores/terminalPalette";
import { useTerminalShortcutsStore } from "../stores/terminalShortcuts";
import { useUiStore } from "../stores/ui";
import { readClipboard, writeClipboard } from "../utils/clipboard";
import { bindTerminalShortcuts } from "../utils/terminalShortcuts";
import TerminalCompletePopup from "./TerminalCompletePopup.vue";
import TerminalFindBar from "./TerminalFindBar.vue";
import TerminalSyncNotice from "./TerminalSyncNotice.vue";
import TerminalZmodemBar from "./TerminalZmodemBar.vue";

const RESIZE_DEBOUNCE_MS = 150;

const props = defineProps<{ session: SshSessionInfo; active: boolean }>();

const sshSessions = useSshSessionsStore();
const palettes = useTerminalPaletteStore();
const shortcuts = useTerminalShortcutsStore();
const settings = useSettingsStore();
const ui = useUiStore();
const backgroundUrl = ref<string | null>(null);

const wrap = ref<HTMLElement | null>(null);
const container = ref<HTMLElement | null>(null);
/** Replaying the daemon scrollback failed: the pane may be missing output. */
const syncError = ref<string | null>(null);
const retrying = ref(false);

async function retrySync(): Promise<void> {
  if (retrying.value) {
    return;
  }
  retrying.value = true;
  syncError.value = null;
  try {
    await sshSessions.attach(props.session.id);
  } finally {
    retrying.value = false;
  }
}

let terminal: Terminal | null = null;
let fit: FitAddon | null = null;
let disposeSink: (() => void) | null = null;
let disposeShortcuts: (() => void) | null = null;
let disposeComplete: (() => void) | null = null;
let disposeFind: (() => void) | null = null;
let colorizer: LogColorizeStream | null = null;
let observer: ResizeObserver | null = null;
let resizeTimer: number | null = null;

const repaint = createRepaintNudge({
  ready: () => {
    const host = container.value;
    return (
      props.active &&
      terminal !== null &&
      host !== null &&
      host.clientWidth >= 16 &&
      host.clientHeight >= 16
    );
  },
  size: () => (terminal === null ? null : { cols: terminal.cols, rows: terminal.rows }),
  resize: (cols, rows) => sshSessions.resize(props.session.id, cols, rows),
});
/** Only the first replay after mounting starts from an empty screen. */
let awaitingFirstReplay = true;

function onFirstReplay(delivered: number): void {
  if (!awaitingFirstReplay) {
    return;
  }
  awaitingFirstReplay = false;
  if (delivered > 0 && props.session.state === "connected") {
    repaint.arm();
    void repaint.run();
  }
}

const { paletteStyle, paint, resolvedPalette } = useXtermPalette({
  scope: "remote",
  getTerminal: () => terminal,
  getHost: () => wrap.value,
  transparentBackground: () => backgroundUrl.value !== null,
});

const hostStyle = computed(() => {
  const path = settings.settings?.terminalBackgroundPath ?? null;
  const opacity = settings.settings?.terminalBackgroundOpacity ?? 14;
  if (backgroundUrl.value === null || path === null) {
    return paletteStyle.value;
  }
  return terminalBackdropHostStyle(paletteStyle.value, {
    backgroundUrl: backgroundUrl.value,
    opacity,
    paletteBackground: resolvedPalette.value.background,
  });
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

const complete = useTerminalComplete({
  session: () => props.session,
  active: () => props.active,
  cwd: () => sshSessions.cwdOf(props.session.id),
  send: (data) => {
    void sshSessions.sendInput(props.session.id, data);
  },
});
const completeOpen = complete.open;
const completeItems = complete.items;
const completeSelected = complete.selected;
const completeCursor = complete.cursor;
const completeHostSize = complete.hostSize;
const completeSettingsOpen = complete.settingsOpen;

const find = useTerminalFind({
  active: () => props.active,
  decorations: () => terminalSearchDecorations(ui.resolvedTheme),
});
const findOpen = find.open;
const findQuery = find.query;
const findMatchLabel = find.matchLabel;
const findResultCount = find.resultCount;

const zmodem = useTerminalZmodem({
  send: (bytes) => sshSessions.sendBytes(props.session.id, bytes),
  write: (bytes) => {
    colorizer?.writeBytes(bytes);
  },
  notify: (kind, message) => {
    ui.notify(kind, message);
  },
});
const zmodemProgress = zmodem.progress;

onMounted(() => {
  const host = container.value;
  const frame = wrap.value;
  if (host === null || frame === null) {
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
  const searchAddon = new SearchAddon();
  terminal.loadAddon(searchAddon);
  terminal.open(host);
  paint();
  disposeComplete = complete.attach(terminal, frame, host);
  disposeFind = find.attach(searchAddon, frame);
  disposeShortcuts = bindTerminalShortcuts(terminal, host, {
    settings: () => shortcuts.settings,
    writeClipboard,
    readClipboard,
    onPasteFailed: () => ui.notify("info", "剪贴板里没有可粘贴的文本"),
    beforeKey: (event) => find.handleKey(event) && complete.handleKey(event),
    onFind: find.openFind,
  });
  syncSize();

  colorizer = new LogColorizeStream(
    (data) => {
      terminal?.write(data);
    },
    { enabled: () => palettes.settingsOf("remote").colorizeLogs !== false },
  );
  // Replays daemon-side scrollback, then streams live output.
  disposeSink = sshSessions.registerSink(
    props.session.id,
    (bytes, source) => {
      zmodem.consume(bytes, source);
    },
    {
      onReplayed: (delivered) => {
        syncError.value = null;
        onFirstReplay(delivered);
      },
      onFailed: (caught) => {
        syncError.value = toDaemonError(caught).message;
      },
    },
  );
  terminal.onData((data) => {
    if (!zmodem.handleInput(data)) {
      return;
    }
    complete.handleData(data);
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
      if (terminal !== null) {
        terminal.refresh(0, terminal.rows - 1);
      }
      void repaint.run();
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
  disposeFind?.();
  disposeComplete?.();
  disposeShortcuts?.();
  disposeSink?.();
  zmodem.dispose();
  colorizer?.dispose();
  colorizer = null;
  terminal?.dispose();
  terminal = null;
});
</script>

<template>
  <div
    ref="wrap"
    class="terminal-host"
    :class="{ 'terminal-host--backdrop': backgroundUrl !== null }"
    :style="hostStyle"
  >
    <div ref="container" class="terminal-surface"></div>
    <TerminalSyncNotice
      v-if="syncError !== null"
      :message="`终端输出同步失败：${syncError}`"
      :action-label="retrying ? '重试中…' : '重试'"
      :busy="retrying"
      @action="retrySync"
    />
    <TerminalZmodemBar
      v-if="zmodemProgress !== null"
      :progress="zmodemProgress"
      @cancel="zmodem.cancel()"
    />
    <TerminalFindBar
      v-if="findOpen"
      v-model:query="findQuery"
      :input-id="find.inputId"
      :match-label="findMatchLabel"
      :has-matches="findResultCount > 0"
      :assign-input="find.assignInput"
      @next="find.nextMatch()"
      @prev="find.prevMatch()"
      @close="find.closeFind()"
      @keydown="find.onFindInputKeydown"
    />
    <TerminalCompletePopup
      v-if="completeOpen"
      :items="completeItems"
      :selected="completeSelected"
      :cursor="completeCursor"
      :host-size="completeHostSize"
      :settings-open="completeSettingsOpen"
      @accept="complete.accept($event)"
      @hover="complete.hover($event)"
      @toggle-settings="complete.toggleSettings()"
    />
  </div>
</template>

<style scoped>
.terminal-host {
  position: relative;
  height: 100%;
  min-height: 0;
  overflow: visible;
  /* background-color (not shorthand) so backdrop can keep background-image */
  background-color: var(--xt-bg, var(--surface-code));
  color: var(--xt-fg, var(--text-default));
}

.terminal-surface {
  position: relative;
  z-index: 1;
  height: 100%;
  min-height: 0;
  padding: var(--space-2) var(--space-3);
}

.terminal-host--backdrop {
  background-image: var(--terminal-bg-image);
  background-size: cover;
  background-position: center;
}

.terminal-host--backdrop::before {
  content: "";
  position: absolute;
  inset: 0;
  z-index: 0;
  pointer-events: none;
  /* Extra bottom weight so busy bright images stay under terminal text. */
  background: linear-gradient(
    to bottom,
    transparent 30%,
    color-mix(
        in srgb,
        var(--terminal-bg-veil-color, var(--surface-code)) 42%,
        transparent
      )
      100%
  );
}

.terminal-host--backdrop::after {
  content: "";
  position: absolute;
  inset: 0;
  z-index: 0;
  /* longhand + palette colour (not app surface) so scheme matches the veil */
  background-color: var(--terminal-bg-veil-color, var(--surface-code));
  opacity: var(--terminal-bg-veil, 0.86);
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
  /* longhand — shorthand `background` would reset background-image if any */
  background-color: transparent !important;
}
</style>
