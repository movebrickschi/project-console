<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch } from "vue";

import { toDaemonError } from "../api/errors";
import type { HostId, SftpEntry } from "../api/generated";
import {
  FILE_PANE_COLLAPSED_WIDTH,
  FILE_PANE_MIN_WIDTH,
  MONITOR_EXPANDED_WIDTH,
  TERMINAL_MIN_WIDTH,
  useSessionFilePaneLayout,
} from "../composables/sessionFilePane";
import { useSftpStore } from "../stores/sftp";
import { useUiStore } from "../stores/ui";
import { posixCrumbs } from "../utils/posix";
import SftpDirectoryTree from "./SftpDirectoryTree.vue";
import SftpEntryContextMenu from "./SftpEntryContextMenu.vue";

defineOptions({ name: "SessionFilePane" });

/** Missing key means collapsed: connecting SSH must not spread a file tree. */
const COLLAPSED_KEY = "pc.files.collapsed";
const RESIZE_STEP = 16;

const props = defineProps<{
  hostId: HostId;
  hostName: string;
  cwd?: string | null;
  active: boolean;
}>();

const sftp = useSftpStore();
const ui = useUiStore();
const {
  expandedWidth,
  resizing,
  width,
  maxWidth,
  resizeTo,
  resizeBy,
  reset,
  beginResize,
  endResize,
  applyWidthBudget,
  retainWidthBudget,
  clearWidthBudget,
} = useSessionFilePaneLayout();
let workspaceObserver: ResizeObserver | null = null;
let monitorObserver: MutationObserver | null = null;
const collapsed = ref(window.localStorage.getItem(COLLAPSED_KEY) !== "0");
const opening = ref(false);
const paneEl = ref<HTMLElement | null>(null);

const session = computed(() => sftp.sessionForHost(props.hostId));
const browse = computed(() => (session.value === null ? null : sftp.browseOf(session.value.id)));
const crumbs = computed(() => posixCrumbs(browse.value?.currentPath || "/"));

const paneWidth = computed(() => (collapsed.value ? FILE_PANE_COLLAPSED_WIDTH : width.value));

const menuOpen = ref(false);
const menuEntry = ref<SftpEntry | null>(null);
const menuX = ref(0);
const menuY = ref(0);

function openEntryMenu(entry: SftpEntry | null, event: MouseEvent): void {
  menuEntry.value = entry;
  menuX.value = event.clientX;
  menuY.value = event.clientY;
  menuOpen.value = true;
  if (entry !== null && session.value !== null) {
    sftp.selectPath(session.value.id, entry.path);
  }
}

/** True when collapse was forced by the width budget (reversible). */
const autoCollapsed = ref(false);
/** Sidecar retain token for this pane instance. */
const retainedSessionId = ref<string | null>(null);

function toggleCollapsed(): void {
  collapsed.value = !collapsed.value;
  autoCollapsed.value = false;
  window.localStorage.setItem(COLLAPSED_KEY, collapsed.value ? "1" : "0");
  if (!collapsed.value) {
    // Manual expand: re-run the budget so a still-too-narrow layout collapses again.
    syncWidthBudget();
    if (!collapsed.value) {
      void ensureSession();
    }
  }
}

function widthAt(event: PointerEvent): number {
  const left = paneEl.value?.getBoundingClientRect().left ?? 0;
  return event.clientX - left;
}

function onResizeStart(event: PointerEvent): void {
  if (event.button !== 0 || collapsed.value) {
    return;
  }
  (event.currentTarget as Element).setPointerCapture(event.pointerId);
  beginResize();
  event.preventDefault();
}

function onResizeMove(event: PointerEvent): void {
  if (!resizing.value) {
    return;
  }
  resizeTo(widthAt(event));
}

function onResizeEnd(event: PointerEvent): void {
  if (!resizing.value) {
    return;
  }
  (event.currentTarget as Element).releasePointerCapture(event.pointerId);
  endResize();
}

function onResizeKey(event: KeyboardEvent): void {
  switch (event.key) {
    case "ArrowLeft":
      resizeBy(-RESIZE_STEP);
      break;
    case "ArrowRight":
      resizeBy(RESIZE_STEP);
      break;
    case "Home":
      resizeTo(FILE_PANE_MIN_WIDTH);
      break;
    case "End":
      resizeTo(maxWidth.value);
      break;
    default:
      return;
  }
  event.preventDefault();
}

async function ensureSession(): Promise<void> {
  if (collapsed.value || !props.active || opening.value) {
    return;
  }
  opening.value = true;
  try {
    const opened = await sftp.openForHost(props.hostId, props.cwd ?? null, { activate: false });
    if (retainedSessionId.value !== opened.id) {
      if (retainedSessionId.value !== null) {
        void sftp.releaseSidecar(retainedSessionId.value);
      }
      sftp.retainSidecar(opened.id);
      retainedSessionId.value = opened.id;
    }
  } catch (caught) {
    ui.reportError(toDaemonError(caught), `打开「${props.hostName}」的文件树失败`);
  } finally {
    opening.value = false;
  }
}

async function retrySession(): Promise<void> {
  if (opening.value) {
    return;
  }
  const current = session.value;
  if (current !== null && (current.state === "failed" || current.state === "closed")) {
    opening.value = true;
    try {
      await sftp.reconnect(current.id);
    } catch (caught) {
      ui.reportError(toDaemonError(caught), `重新连接「${props.hostName}」的文件树失败`);
    } finally {
      opening.value = false;
    }
    return;
  }
  await ensureSession();
}

function monitorExpandedFromWorkspace(workspace: HTMLElement): boolean {
  const monitor = workspace.querySelector(".monitor");
  if (!(monitor instanceof HTMLElement)) {
    return true;
  }
  return !monitor.classList.contains("monitor--collapsed");
}

function requestMonitorCollapse(workspace: HTMLElement): void {
  const monitor = workspace.querySelector(".monitor");
  if (!(monitor instanceof HTMLElement) || monitor.classList.contains("monitor--collapsed")) {
    return;
  }
  const button = monitor.querySelector<HTMLButtonElement>("button.collapse");
  button?.click();
}

function syncWidthBudget(): void {
  const workspace = paneEl.value?.parentElement;
  if (workspace === null || workspace === undefined) {
    return;
  }
  // jsdom / detached mounts report 0 — do not collapse or clamp from that.
  if (workspace.clientWidth <= 0) {
    return;
  }
  const monitorExpanded = monitorExpandedFromWorkspace(workspace);
  const shouldCollapse = applyWidthBudget(workspace.clientWidth, monitorExpanded);
  if (shouldCollapse) {
    if (!collapsed.value) {
      collapsed.value = true;
      autoCollapsed.value = true;
      // Do not persist auto-collapse as the operator's preference.
    }
    // Still too narrow with the file pane collapsed: collapse the monitor too.
    const afterFiles = workspace.clientWidth - FILE_PANE_COLLAPSED_WIDTH;
    if (monitorExpanded && afterFiles < TERMINAL_MIN_WIDTH + MONITOR_EXPANDED_WIDTH) {
      // Prefer collapsing monitor when terminal + expanded monitor still cannot fit.
      requestMonitorCollapse(workspace);
    }
  } else if (autoCollapsed.value && collapsed.value) {
    collapsed.value = false;
    autoCollapsed.value = false;
    void ensureSession();
  }
}

function bindWorkspaceObservers(): void {
  const workspace = paneEl.value?.parentElement;
  if (workspace === null || workspace === undefined) {
    return;
  }
  workspaceObserver?.disconnect();
  monitorObserver?.disconnect();
  workspaceObserver = new ResizeObserver(() => syncWidthBudget());
  workspaceObserver.observe(workspace);
  const monitor = workspace.querySelector(".monitor");
  if (monitor !== null) {
    monitorObserver = new MutationObserver(() => syncWidthBudget());
    monitorObserver.observe(monitor, { attributes: true, attributeFilter: ["class"] });
  }
  syncWidthBudget();
}

onMounted(() => {
  retainWidthBudget();
  void sftp.ensureLoaded();
  bindWorkspaceObservers();
});

onBeforeUnmount(() => {
  workspaceObserver?.disconnect();
  workspaceObserver = null;
  monitorObserver?.disconnect();
  monitorObserver = null;
  clearWidthBudget();
  if (retainedSessionId.value !== null) {
    void sftp.releaseSidecar(retainedSessionId.value);
    retainedSessionId.value = null;
  }
});

watch(
  [() => props.active, collapsed],
  ([active, isCollapsed]) => {
    if (active && !isCollapsed) {
      void ensureSession();
    }
  },
  { immediate: true },
);

watch(
  () => props.cwd,
  (cwd) => {
    if (collapsed.value || !props.active || session.value === null) {
      return;
    }
    if (typeof cwd === "string" && cwd !== "") {
      // Follow terminal cwd only when the tree is empty / already there;
      // openForHost enforces that unless `follow: true`.
      void sftp.openForHost(props.hostId, cwd, { activate: false });
    }
  },
);
</script>

<template>
  <aside
    ref="paneEl"
    class="files"
    :class="{ 'files--collapsed': collapsed, 'files--resizing': resizing }"
    :style="{ width: `${paneWidth}px`, minWidth: `${paneWidth}px` }"
    aria-label="远程文件"
  >
    <header class="toolbar">
      <button
        type="button"
        class="collapse"
        :title="collapsed ? '展开文件' : '收起文件'"
        :aria-expanded="!collapsed"
        @click="toggleCollapsed"
      >
        <svg viewBox="0 0 16 16" width="14" height="14" aria-hidden="true">
          <path
            d="M10 3 5 8l5 5"
            fill="none"
            stroke="currentColor"
            stroke-width="1.6"
            stroke-linecap="round"
            stroke-linejoin="round"
          />
        </svg>
        <span class="collapse-label">文件</span>
      </button>

      <template v-if="!collapsed && session !== null">
        <button
          type="button"
          class="tool"
          title="刷新"
          :disabled="browse?.loading === true"
          @click="sftp.refreshDirectory(session.id)"
        >
          刷新
        </button>
        <button
          type="button"
          class="tool"
          title="上一级"
          :disabled="browse?.currentPath === '/' || browse?.currentPath === ''"
          @click="sftp.goUp(session.id)"
        >
          上一级
        </button>
      </template>
    </header>

    <div v-if="!collapsed" class="body">
      <p v-if="session === null" class="hint muted">
        <template v-if="opening">正在打开文件会话…</template>
        <button v-else type="button" class="tool" @click="ensureSession">打开文件树</button>
      </p>
      <p v-else-if="session.state === 'connecting'" class="hint muted">正在连接 {{ hostName }}…</p>
      <p v-else-if="session.state === 'failed'" class="hint error">
        连接失败：{{ session.error ?? "未知原因" }}
        <button type="button" class="tool" :disabled="opening" @click="retrySession">连接</button>
      </p>
      <p v-else-if="session.state === 'closed'" class="hint muted">
        文件会话已断开。
        <button type="button" class="tool" :disabled="opening" @click="retrySession">连接</button>
      </p>
      <template v-else>
        <nav v-if="browse !== null" class="crumbs" :title="browse.currentPath" aria-label="当前路径">
          <template v-for="(crumb, index) in crumbs" :key="crumb.path">
            <span v-if="index > 0" class="sep">/</span>
            <button type="button" class="crumb" @click="sftp.loadDirectory(session.id, crumb.path)">
              {{ crumb.label }}
            </button>
          </template>
        </nav>
        <div class="tree scroll-y" @contextmenu.prevent="openEntryMenu(null, $event)">
          <SftpDirectoryTree
            :session-id="session.id"
            path="/"
            label="/"
            :depth="0"
            @entry-menu="openEntryMenu($event.entry, $event.event)"
          />
        </div>
      </template>
    </div>

    <SftpEntryContextMenu
      v-if="session !== null"
      :session="session"
      :open="menuOpen"
      :x="menuX"
      :y="menuY"
      :entry="menuEntry"
      @close="menuOpen = false"
    />

    <div
      v-if="!collapsed"
      class="resizer"
      role="separator"
      aria-orientation="vertical"
      aria-label="调整文件栏宽度"
      :aria-valuenow="expandedWidth"
      :aria-valuemin="FILE_PANE_MIN_WIDTH"
      :aria-valuemax="maxWidth"
      tabindex="0"
      @pointerdown="onResizeStart"
      @pointermove="onResizeMove"
      @pointerup="onResizeEnd"
      @pointercancel="onResizeEnd"
      @dblclick="reset()"
      @keydown="onResizeKey"
    ></div>
  </aside>
</template>

<style scoped>
.files {
  position: relative;
  display: grid;
  grid-template-rows: auto minmax(0, 1fr);
  min-height: 0;
  align-self: stretch;
  background: var(--surface-sunken);
  transition:
    width var(--duration-2) var(--ease-out),
    min-width var(--duration-2) var(--ease-out);
}

.files--resizing {
  transition: none;
}

.resizer {
  position: absolute;
  top: 0;
  right: -3px;
  bottom: 0;
  z-index: 3;
  width: 7px;
  cursor: col-resize;
  touch-action: none;
}

.resizer::after {
  content: "";
  position: absolute;
  top: 0;
  bottom: 0;
  left: 3px;
  width: 1px;
  background: var(--accent);
  opacity: 0;
  transition: opacity var(--transition);
}

.resizer:hover::after,
.files--resizing .resizer::after {
  opacity: 1;
}

.toolbar {
  display: flex;
  align-items: center;
  gap: 4px;
  min-width: 0;
  padding: 6px 8px 4px;
}

.files--collapsed .toolbar {
  justify-content: center;
  padding: 8px 4px 0;
}

.collapse {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  min-height: 28px;
  padding: 0 6px;
  border: 0;
  border-radius: var(--radius-sm);
  background: transparent;
  color: var(--text-muted);
  cursor: pointer;
  font-size: 12px;
  font-weight: 600;
}

.collapse:hover {
  background: var(--surface-hover);
  color: var(--text-strong);
}

.files--collapsed .collapse {
  flex-direction: column;
  gap: 6px;
  width: 100%;
  min-height: 0;
  padding: 10px 0 12px;
  border-radius: 0 var(--radius-md) var(--radius-md) 0;
  background: var(--surface-raised);
  box-shadow: var(--shadow-sm);
}

.files--collapsed .collapse svg {
  transform: rotate(180deg);
}

.files--collapsed .collapse-label {
  writing-mode: vertical-rl;
  letter-spacing: 0.18em;
  font-size: 11px;
}

.tool {
  min-height: 24px;
  padding: 0 6px;
  border: 0;
  border-radius: var(--radius-sm);
  background: transparent;
  color: var(--text-muted);
  cursor: pointer;
  font-size: 11px;
}

.tool:hover:not(:disabled) {
  background: var(--surface-hover);
  color: var(--text-strong);
}

.tool:disabled {
  opacity: 0.45;
}

.body {
  display: grid;
  grid-template-rows: auto minmax(0, 1fr);
  min-height: 0;
  min-width: 0;
}

.hint {
  margin: 8px;
  font-size: 12px;
}

.hint.error {
  color: var(--state-error);
}

.crumbs {
  display: flex;
  align-items: center;
  gap: 2px;
  min-width: 0;
  padding: 0 8px 6px;
  overflow-x: auto;
  color: var(--text-muted);
  font-size: 11px;
  white-space: nowrap;
}

.crumb {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  max-width: 9rem;
  flex: none;
  padding: 1px 4px;
  border: 0;
  border-radius: var(--radius-sm);
  background: transparent;
  color: inherit;
  cursor: pointer;
}

.crumb:hover {
  color: var(--text-strong);
  background: var(--surface-hover);
}

.sep {
  flex: none;
}

.tree {
  min-height: 0;
  padding: 0 6px 8px;
}
</style>
