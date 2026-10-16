<script setup lang="ts">
import { onBeforeUnmount, onMounted, ref, watch } from "vue";

import { FitAddon } from "@xterm/addon-fit";
import { SearchAddon } from "@xterm/addon-search";
import { Terminal } from "@xterm/xterm";
import "@xterm/xterm/css/xterm.css";
import "../styles/xterm-palette.css";

import { toDaemonError } from "../api/errors";
import type { ShellSessionInfo } from "../api/generated";
import { terminalSearchDecorations, useTerminalFind } from "../composables/terminalFind";
import { createRepaintNudge } from "../composables/terminalRepaint";
import { useTerminalZmodem } from "../composables/terminalZmodem";
import { readCssVar, useXtermPalette } from "../composables/xtermPalette";
import { hasVisibleTerminalOutput } from "../utils/ansi";
import { readClipboard, writeClipboard } from "../utils/clipboard";
import { LogColorizeStream } from "../utils/logColorize";
import { toXtermTheme } from "../utils/terminalPalette";
import { bindTerminalShortcuts } from "../utils/terminalShortcuts";
import { useShellSessionsStore } from "../stores/shellSessions";
import { useTerminalPaletteStore } from "../stores/terminalPalette";
import { useTerminalShortcutsStore } from "../stores/terminalShortcuts";
import { useUiStore } from "../stores/ui";
import LoadingState from "./LoadingState.vue";
import TerminalFindBar from "./TerminalFindBar.vue";
import TerminalSyncNotice from "./TerminalSyncNotice.vue";
import TerminalZmodemBar from "./TerminalZmodemBar.vue";

const RESIZE_DEBOUNCE_MS = 150;
/** After this long without visible output the startup overlay gives way. */
const STARTUP_OVERLAY_TIMEOUT_MS = 10_000;

const props = defineProps<{ session: ShellSessionInfo; active: boolean }>();
const emit = defineEmits<{ reconnect: [] }>();

const shellSessions = useShellSessionsStore();
const palettes = useTerminalPaletteStore();
const shortcuts = useTerminalShortcutsStore();
const ui = useUiStore();

const wrap = ref<HTMLElement | null>(null);
const container = ref<HTMLElement | null>(null);
/**
 * Whether the console is genuinely still launching.
 *
 * Switching back to the local page remounts every terminal. A session that has
 * already produced output must not show the startup overlay again: it used to
 * wait for "visible" bytes that, for an idle or full-screen program, might
 * never come, leaving the pane stuck on the spinner.
 */
function isLaunching(session: ShellSessionInfo): boolean {
  return (
    session.state === "connecting" || (session.state === "connected" && session.lastSeq === 0)
  );
}

const starting = ref(isLaunching(props.session));
/** Still "connecting" after the overlay timed out: offer a reconnect. */
const stalled = ref(false);
/** Replaying the daemon scrollback failed: offer a retry. */
const syncError = ref<string | null>(null);
const retrying = ref(false);
let startupTimer: number | null = null;

function clearStartupTimer(): void {
  if (startupTimer !== null) {
    window.clearTimeout(startupTimer);
    startupTimer = null;
  }
}

function stopStarting(): void {
  starting.value = false;
  clearStartupTimer();
}

async function retrySync(): Promise<void> {
  if (retrying.value) {
    return;
  }
  retrying.value = true;
  syncError.value = null;
  try {
    await shellSessions.attach(props.session.id);
  } finally {
    retrying.value = false;
  }
}

let terminal: Terminal | null = null;
let fit: FitAddon | null = null;
let disposeSink: (() => void) | null = null;
let disposeShortcuts: (() => void) | null = null;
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
  resize: (cols, rows) => shellSessions.resize(props.session.id, cols, rows),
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
  scope: "local",
  getTerminal: () => terminal,
  getHost: () => wrap.value,
});

const find = useTerminalFind({
  active: () => props.active,
  decorations: () => terminalSearchDecorations(ui.resolvedTheme),
});
const findOpen = find.open;
const findQuery = find.query;
const findMatchLabel = find.matchLabel;
const findResultCount = find.resultCount;

const zmodem = useTerminalZmodem({
  send: (bytes) => shellSessions.sendBytes(props.session.id, bytes),
  write: (bytes) => {
    colorizer?.writeBytes(bytes);
  },
  notify: (kind, message) => {
    ui.notify(kind, message);
  },
});
const zmodemProgress = zmodem.progress;

function syncSize(): void {
  if (terminal === null || fit === null || !props.active) {
    return;
  }
  const host = container.value;
  if (host === null || host.clientWidth < 16 || host.clientHeight < 16) {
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
  const frame = wrap.value;
  if (host === null || frame === null) {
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
  const searchAddon = new SearchAddon();
  terminal.loadAddon(searchAddon);
  terminal.open(host);
  paint();
  disposeFind = find.attach(searchAddon, frame);
  disposeShortcuts = bindTerminalShortcuts(terminal, host, {
    settings: () => shortcuts.settings,
    writeClipboard,
    readClipboard,
    onPasteFailed: () => ui.notify("info", "剪贴板里没有可粘贴的文本"),
    beforeKey: (event) => find.handleKey(event),
    onFind: find.openFind,
  });
  syncSize();
  colorizer = new LogColorizeStream(
    (data) => {
      terminal?.write(data);
    },
    { enabled: () => palettes.settingsOf("local").colorizeLogs !== false },
  );
  disposeSink = shellSessions.registerSink(
    props.session.id,
    (bytes, source) => {
      if (starting.value && hasVisibleTerminalOutput(bytes)) {
        stopStarting();
        stalled.value = false;
      }
      zmodem.consume(bytes, source);
    },
    {
      onReplayed: (delivered) => {
        syncError.value = null;
        onFirstReplay(delivered);
      },
      onFailed: (caught) => {
        syncError.value = toDaemonError(caught).message;
        stopStarting();
      },
    },
  );
  if (starting.value) {
    startupTimer = window.setTimeout(() => {
      startupTimer = null;
      if (!starting.value) {
        return;
      }
      starting.value = false;
      stalled.value = props.session.state === "connecting";
    }, STARTUP_OVERLAY_TIMEOUT_MS);
  }
  terminal.onData((data) => {
    if (!zmodem.handleInput(data)) {
      return;
    }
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
      // Hidden (display: none) panes keep writing into the buffer; repaint and
      // refit now that the pane has a size again.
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
  () => props.session.state,
  (state) => {
    if (state === "failed" || state === "closed") {
      stopStarting();
      stalled.value = false;
    } else if (state === "connected") {
      stalled.value = false;
    }
  },
);

onBeforeUnmount(() => {
  clearStartupTimer();
  if (resizeTimer !== null) {
    window.clearTimeout(resizeTimer);
  }
  observer?.disconnect();
  disposeFind?.();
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
  <div ref="wrap" class="terminal-host" :style="paletteStyle">
    <div ref="container" class="terminal-surface"></div>
    <Transition name="startup">
      <div v-if="starting" class="startup-overlay" role="status">
        <LoadingState :label="`正在启动 ${session.title}…`" />
      </div>
    </Transition>
    <TerminalSyncNotice
      v-if="syncError !== null"
      :message="`终端输出同步失败：${syncError}`"
      :action-label="retrying ? '重试中…' : '重试'"
      :busy="retrying"
      @action="retrySync"
    />
    <TerminalSyncNotice
      v-else-if="stalled"
      tone="muted"
      :message="`${session.title} 启动超时，仍未响应。`"
      action-label="连接"
      @action="emit('reconnect')"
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
  </div>
</template>

<style scoped>
.terminal-host {
  position: relative;
  width: 100%;
  height: 100%;
  min-width: 0;
  min-height: 0;
  overflow: hidden;
  /* background-color (not shorthand) — same rule as SshTerminal backdrop safety */
  background-color: var(--xt-bg, var(--surface-code));
  color: var(--xt-fg, var(--text-default));
}

.terminal-surface {
  width: 100%;
  height: 100%;
  min-width: 0;
  min-height: 0;
  overflow: hidden;
  padding: var(--space-2) var(--space-3);
}

.terminal-host :deep(.xterm) {
  width: 100%;
  height: 100%;
  overflow: hidden;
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

.startup-overlay {
  position: absolute;
  inset: 0;
  z-index: 30;
  display: grid;
  place-items: center;
  width: 100%;
  max-width: 100%;
  background-color: var(--xt-bg, var(--surface-code));
  pointer-events: none;
}

.startup-leave-active {
  transition: opacity var(--duration-1) var(--ease-in);
}

.startup-leave-to {
  opacity: 0;
}
</style>
