<script setup lang="ts">
import { computed, nextTick, ref, useId, watch } from "vue";

import type { RemotePathEntry, SshSessionInfo, TerminalHistoryEntry } from "../api/generated";
import { api } from "../api/client";
import { toDaemonError } from "../api/errors";
import { paletteHostStyle, readCssVar } from "../composables/xtermPalette";
import { useSshSessionsStore } from "../stores/sshSessions";
import { useTerminalPaletteStore } from "../stores/terminalPalette";
import { useUiStore } from "../stores/ui";
import { tokenizeCommand, replaceToken } from "../utils/commandTokens";
import { resolvePalette } from "../utils/terminalPalette";

defineOptions({ name: "TerminalCommandBar" });

const props = defineProps<{ session: SshSessionInfo; active: boolean }>();

const sshSessions = useSshSessionsStore();
const palettes = useTerminalPaletteStore();
const ui = useUiStore();
// One bar per SSH session is mounted at once; a fixed id would point every
// label at the first one.
const inputId = `terminal-command-${useId()}`;
const input = ref("");
const inputEl = ref<HTMLInputElement | null>(null);
const history = ref<TerminalHistoryEntry[]>([]);
const historyIndex = ref(-1);
const tokenIndex = ref(-1);
const pathOpen = ref(false);
const pathEntries = ref<RemotePathEntry[]>([]);
const pathDir = ref("/");
const pathError = ref<string | null>(null);

const suggestions = computed(() => {
  const needle = input.value.trim().toLowerCase();
  if (needle === "") {
    return history.value.slice(0, 12);
  }
  return history.value
    .filter((entry) => entry.value.toLowerCase().includes(needle))
    .slice(0, 12);
});

const showSuggest = computed(
  () => props.active && historyIndex.value < 0 && suggestions.value.length > 0 && input.value.length > 0,
);

const barStyle = computed(() => {
  const palette = resolvePalette(palettes.settingsOf("remote"), {
    cssVar: readCssVar,
    appTheme: ui.resolvedTheme,
  });
  return {
    ...paletteHostStyle(palette, palette.background),
    color: palette.foreground,
  };
});

async function loadHistory(): Promise<void> {
  try {
    const result = await api.listTerminalHistory({
      hostId: props.session.hostId,
      kind: "command",
      query: null,
      limit: 500,
    });
    history.value = result.items;
  } catch {
    history.value = [];
  }
}

async function send(): Promise<void> {
  const command = input.value;
  if (command.trim() === "" || props.session.state !== "connected") {
    return;
  }
  await sshSessions.sendInput(props.session.id, `${command}\r`);
  input.value = "";
  historyIndex.value = -1;
  tokenIndex.value = -1;
  void loadHistory();
}

function applyHistory(delta: number): void {
  const items = suggestions.value.length > 0 && input.value !== "" ? suggestions.value : history.value;
  if (items.length === 0) {
    return;
  }
  const next = historyIndex.value < 0 ? 0 : historyIndex.value + delta;
  if (next < 0 || next >= items.length) {
    return;
  }
  historyIndex.value = next;
  tokenIndex.value = -1;
  input.value = items[next]?.value ?? input.value;
}

function cycleToken(delta: number): boolean {
  const tokens = tokenizeCommand(input.value);
  if (tokens.length === 0 || historyIndex.value < 0) {
    return false;
  }
  const next = tokenIndex.value < 0 ? 0 : (tokenIndex.value + delta + tokens.length) % tokens.length;
  tokenIndex.value = next;
  const token = tokens[next];
  if (token === undefined) {
    return false;
  }
  void nextTick(() => {
    inputEl.value?.setSelectionRange(token.start, token.end);
  });
  return true;
}

function onKeydown(event: KeyboardEvent): void {
  // An IME is still composing (Chinese input): Enter picks the candidate,
  // it must not submit a half-typed value.
  if (event.isComposing || event.keyCode === 229) {
    return;
  }
  if (event.key === "ArrowUp") {
    event.preventDefault();
    applyHistory(1);
    return;
  }
  if (event.key === "ArrowDown") {
    event.preventDefault();
    applyHistory(-1);
    return;
  }
  if (event.key === "ArrowLeft" && cycleToken(-1)) {
    event.preventDefault();
    return;
  }
  if (event.key === "ArrowRight" && cycleToken(1)) {
    event.preventDefault();
    return;
  }
  if (event.key === "Enter") {
    event.preventDefault();
    void send();
  }
}

function pickSuggestion(entry: TerminalHistoryEntry): void {
  input.value = entry.value;
  historyIndex.value = history.value.findIndex((item) => item.id === entry.id);
  tokenIndex.value = -1;
  inputEl.value?.focus();
}

async function openPaths(): Promise<void> {
  pathOpen.value = !pathOpen.value;
  if (!pathOpen.value) {
    return;
  }
  const cwd = sshSessions.cwdOf(props.session.id) ?? "~";
  await loadPaths(cwd);
}

async function loadPaths(path: string): Promise<void> {
  pathError.value = null;
  try {
    const result = await api.listHostPaths({ sessionId: props.session.id, path });
    pathDir.value = result.path;
    pathEntries.value = result.entries;
    await api.recordTerminalHistory({
      hostId: props.session.hostId,
      kind: "path",
      value: result.path,
    });
  } catch (error) {
    // RPC failures arrive as plain DaemonError objects, not Error instances.
    pathError.value = toDaemonError(error).message || "无法列出目录";
  }
}

function insertPath(entry: RemotePathEntry): void {
  const tokens = tokenizeCommand(input.value);
  const token = tokenIndex.value >= 0 ? tokens[tokenIndex.value] : null;
  if (token) {
    input.value = replaceToken(input.value, token, entry.path);
  } else if (input.value.trim() === "") {
    input.value = entry.path;
  } else {
    input.value = `${input.value.trimEnd()} ${entry.path}`;
  }
  pathOpen.value = false;
  inputEl.value?.focus();
}

watch(
  () => props.session.hostId,
  () => {
    void loadHistory();
  },
  { immediate: true },
);

watch(
  () => props.active,
  (active) => {
    if (active) {
      void loadHistory();
    }
  },
);
</script>

<template>
  <div class="bar" :style="barStyle">
    <label class="sr-label" :for="inputId">命令输入</label>
    <input
      :id="inputId"
      ref="inputEl"
      v-model="input"
      class="input command"
      type="text"
      :disabled="session.state !== 'connected'"
      placeholder="输入命令…"
      autocomplete="off"
      spellcheck="false"
      @keydown="onKeydown"
    />
    <button type="button" class="button" :disabled="session.state !== 'connected'" @click="openPaths">
      路径
    </button>
    <button type="button" class="button button--primary" :disabled="session.state !== 'connected'" @click="send">
      发送
    </button>

    <ul v-if="showSuggest" class="suggest" role="listbox">
      <li v-for="entry in suggestions" :key="entry.id">
        <button type="button" class="suggest-item" @click="pickSuggestion(entry)">
          <span class="cmd">{{ entry.value }}</span>
          <span class="muted">{{ entry.useCount }}</span>
        </button>
      </li>
    </ul>

    <div v-if="pathOpen" class="paths">
      <header class="paths-head">
        <strong>{{ pathDir }}</strong>
        <button type="button" class="link" @click="loadPaths(pathDir === '/' ? '/' : pathDir.replace(/\/[^/]+$/, '') || '/')">
          上级
        </button>
      </header>
      <p v-if="pathError" class="error">{{ pathError }}</p>
      <ul class="path-list">
        <li v-for="entry in pathEntries" :key="entry.path">
          <button
            type="button"
            class="path-item"
            @click="entry.isDir ? loadPaths(entry.path) : insertPath(entry)"
            @dblclick="insertPath(entry)"
          >
            <span class="muted">{{ entry.isDir ? "目录" : "文件" }}</span>
            <span>{{ entry.name }}</span>
          </button>
        </li>
      </ul>
      <p class="muted hint">单击目录进入，双击插入路径；文件单击即插入。</p>
    </div>
  </div>
</template>

<style scoped>
.bar {
  position: relative;
  display: grid;
  grid-template-columns: minmax(0, 1fr) auto auto;
  align-items: center;
  gap: var(--space-2);
  min-width: 0;
  padding: 6px var(--space-3);
  background-color: var(--xt-bg, var(--surface-code));
  color: var(--xt-fg, var(--text-default));
}

.sr-label {
  position: absolute;
  width: 1px;
  height: 1px;
  overflow: hidden;
  clip: rect(0 0 0 0);
}

.command {
  font-family: var(--font-mono);
  color: var(--xt-fg, inherit);
  background: transparent;
  caret-color: var(--xt-cursor, var(--accent));
}

.command::placeholder {
  color: var(--xt-fg, var(--text-muted));
  opacity: 0.45;
}

.suggest,
.paths {
  position: absolute;
  left: var(--space-3);
  right: var(--space-3);
  bottom: calc(100% + 4px);
  z-index: 5;
  margin: 0;
  padding: var(--space-1);
  list-style: none;
  background: var(--xt-bg, var(--surface-raised));
  color: var(--xt-fg, inherit);
  border: none;
  border-radius: var(--radius-md);
  box-shadow: var(--shadow-md);
  max-height: 240px;
  overflow: auto;
}

.suggest-item,
.path-item {
  display: flex;
  width: 100%;
  gap: var(--space-2);
  padding: 6px 8px;
  border: 0;
  background: transparent;
  cursor: pointer;
  text-align: left;
}

.suggest-item:hover,
.path-item:hover {
  background: var(--surface-hover);
}

.cmd {
  flex: 1;
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  font-family: var(--font-mono);
  font-size: 12px;
  color: inherit;
}

.paths-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  padding: 4px 8px;
}

.link {
  border: 0;
  background: transparent;
  color: var(--state-info);
  cursor: pointer;
}

.path-list {
  margin: 0;
  padding: 0;
  list-style: none;
}

.hint,
.error {
  padding: 4px 8px;
  font-size: 12px;
}

.error {
  color: var(--state-error);
}
</style>
