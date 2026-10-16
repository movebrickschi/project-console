<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from "vue";
import { useRoute, useRouter } from "vue-router";

import { api } from "../api/client";
import { toDaemonError } from "../api/errors";
import type { Host, SftpSessionInfo, ShellSessionInfo, SshSessionInfo } from "../api/generated";
import { useHostsDrawerStore } from "../stores/hostsDrawer";
import { useSftpStore } from "../stores/sftp";
import { useShellSessionsStore } from "../stores/shellSessions";
import { useSshSessionsStore } from "../stores/sshSessions";
import { useWorkspaceTabsStore } from "../stores/workspaceTabs";
import { useTerminalPaletteStore } from "../stores/terminalPalette";
import { useTerminalShortcutsStore } from "../stores/terminalShortcuts";
import { useUiStore } from "../stores/ui";

import { shortcutSummary } from "../utils/terminalShortcuts";
import { isDesktopHost } from "../api/client";
import AppIcon from "./AppIcon.vue";
import ContextMenu from "./ContextMenu.vue";
import TerminalPaletteDialog from "./TerminalPaletteDialog.vue";
import TerminalShortcutsDialog from "./TerminalShortcutsDialog.vue";
import WindowControls from "./WindowControls.vue";

/**
 * 工作区顶栏：本地控制台一条，SSH/SFTP 一条，按当前路由切换，互不混排。
 *
 * 会话仍归守护进程，标签只是入口。同一条栏里的顺序按「出现先后」排。
 */
type TabKind = "ssh" | "sftp" | "shell";

interface TabRef {
  kind: TabKind;
  id: string;
}

type WorkspaceTab =
  | { key: string; kind: "ssh"; session: SshSessionInfo }
  | { key: string; kind: "sftp"; session: SftpSessionInfo }
  | { key: string; kind: "shell"; session: ShellSessionInfo };

const sshSessions = useSshSessionsStore();
const shellSessions = useShellSessionsStore();
const sftp = useSftpStore();
const workspace = useWorkspaceTabsStore();
const hostsDrawer = useHostsDrawerStore();
const shortcuts = useTerminalShortcutsStore();
const palettes = useTerminalPaletteStore();
const ui = useUiStore();
const route = useRoute();
const router = useRouter();

const tabOrder = ref<TabRef[]>([]);
const tabListEl = ref<HTMLElement | null>(null);
const addRoot = ref<HTMLElement | null>(null);
const pickerSearchEl = ref<HTMLInputElement | null>(null);

const pickerOpen = ref(false);
const pickerQuery = ref("");
const pickerHosts = ref<Host[]>([]);
const pickerLoading = ref(false);
/** Why the host list could not load; shown in the picker with a retry. */
const pickerError = ref<string | null>(null);
const pickerBusy = ref(false);
const shortcutsOpen = ref(false);
const paletteOpen = ref(false);

const menuTabKey = ref<string | null>(null);
const menuX = ref(0);
const menuY = ref(0);
const renamingKey = ref<string | null>(null);
const renameDraft = ref("");

const desktop = isDesktopHost();
const shortcutHint = computed(() => shortcutSummary(shortcuts.settings));

/** Copy/paste bindings belong to a live PTY, not the project or file views. */
const isTerminalWorkspace = computed(
  () => route.name === "console" || route.name === "hosts",
);

/** The + opens a host (or local shell) session. It does not belong on 项目 / 运行 / 设置. */
const canAddSession = computed(() => route.name === "console" || route.name === "hosts");

/** Hosts drawer trigger lives on the remote strip only while a session is open. */
const showHostsDrawerButton = computed(
  () =>
    route.name === "hosts" &&
    (sshSessions.sessions.length > 0 || sftp.tabSessions.length > 0),
);

watch(
  () => route.name,
  (name) => {
    if (name !== "hosts") {
      hostsDrawer.closeDrawer();
    }
  },
);

const stripKind = computed<"local" | "remote">(() => {
  if (route.name === "console") {
    return "local";
  }
  if (route.name === "hosts") {
    return "remote";
  }
  return workspace.selectedKey?.startsWith("shell:") === true ? "local" : "remote";
});

const paletteScope = computed(() => (stripKind.value === "local" ? "local" : "remote"));
const paletteHint = computed(() => `配色：${palettes.summary(paletteScope.value)}`);

function syncTabOrder(): void {
  const live: TabRef[] = [
    ...shellSessions.sessions.map((session) => ({ kind: "shell" as const, id: session.id })),
    ...sshSessions.sessions.map((session) => ({ kind: "ssh" as const, id: session.id })),
    ...sftp.tabSessions.map((session) => ({ kind: "sftp" as const, id: session.id })),
  ];
  const liveKey = new Set(live.map((tab) => `${tab.kind}:${tab.id}`));
  const kept = tabOrder.value.filter((tab) => liveKey.has(`${tab.kind}:${tab.id}`));
  const keptKey = new Set(kept.map((tab) => `${tab.kind}:${tab.id}`));
  tabOrder.value = [...kept, ...live.filter((tab) => !keptKey.has(`${tab.kind}:${tab.id}`))];
}

watch(
  () => [
    shellSessions.sessions.map((session) => session.id).join("\n"),
    sshSessions.sessions.map((session) => session.id).join("\n"),
    sftp.tabSessions.map((session) => session.id).join("\n"),
  ],
  syncTabOrder,
  { immediate: true },
);

const tabs = computed((): WorkspaceTab[] => {
  const next: WorkspaceTab[] = [];
  const local = stripKind.value === "local";
  for (const ref of tabOrder.value) {
    if (local) {
      if (ref.kind !== "shell") {
        continue;
      }
      const session = shellSessions.sessions.find((item) => item.id === ref.id);
      if (session !== undefined) {
        next.push({ key: `shell:${session.id}`, kind: "shell", session });
      }
      continue;
    }
    if (ref.kind === "ssh") {
      const session = sshSessions.sessions.find((item) => item.id === ref.id);
      if (session !== undefined) {
        next.push({ key: `ssh:${session.id}`, kind: "ssh", session });
      }
    } else if (ref.kind === "sftp") {
      const session = sftp.tabSessions.find((item) => item.id === ref.id);
      if (session !== undefined) {
        next.push({ key: `sftp:${session.id}`, kind: "sftp", session });
      }
    }
  }
  return next;
});

const menuTab = computed(() => tabs.value.find((tab) => tab.key === menuTabKey.value) ?? null);

const menuSsh = computed(() => (menuTab.value?.kind === "ssh" ? menuTab.value.session : null));
const menuShell = computed(() => (menuTab.value?.kind === "shell" ? menuTab.value.session : null));
const menuSftp = computed(() => (menuTab.value?.kind === "sftp" ? menuTab.value.session : null));

const canReconnect = computed(() => {
  const state = menuSsh.value?.state ?? menuShell.value?.state ?? menuSftp.value?.state;
  return state === "closed" || state === "failed";
});

const pickerGroups = computed(() => {
  const query = pickerQuery.value.trim().toLocaleLowerCase();
  const matched =
    query === ""
      ? pickerHosts.value
      : pickerHosts.value.filter((host) => {
          const haystack = [host.name, host.address, host.username, host.group, ...host.tags]
            .join("\n")
            .toLocaleLowerCase();
          return haystack.includes(query);
        });
  const groups = new Map<string, Host[]>();
  for (const host of matched) {
    const bucket = groups.get(host.group);
    if (bucket === undefined) {
      groups.set(host.group, [host]);
    } else {
      bucket.push(host);
    }
  }
  return [...groups.entries()]
    .sort(([left], [right]) => {
      if (left === "") {
        return 1;
      }
      if (right === "") {
        return -1;
      }
      return left.localeCompare(right);
    })
    .map(([group, hosts]) => ({ group, hosts }));
});

function stateVariant(state: SshSessionInfo["state"] | SftpSessionInfo["state"]): string {
  switch (state) {
    case "connected":
      return "running";
    case "connecting":
      return "warn";
    case "closed":
      return "idle";
    default:
      return "error";
  }
}

function tabLabel(tab: WorkspaceTab): string {
  return tab.kind === "shell" ? tab.session.title : tab.session.hostName;
}

function closeLabel(tab: WorkspaceTab): string {
  if (tab.kind === "shell") {
    return `关闭控制台 ${tab.session.title}`;
  }
  if (tab.kind === "sftp") {
    return `关闭文件会话 ${tab.session.hostName}`;
  }
  return `关闭会话 ${tab.session.hostName}`;
}

function tabTitle(tab: WorkspaceTab): string {
  if (tab.kind === "shell") {
    return `${tab.session.title} · ${tab.session.cwd}`;
  }
  const session = tab.session;
  const endpoint = `${session.username}@${session.address}:${session.port}`;
  return tab.kind === "sftp"
    ? `${session.hostName} 文件 · ${endpoint}`
    : `${session.hostName} · ${endpoint}`;
}

function isTabActive(tab: WorkspaceTab): boolean {
  if (tab.kind === "ssh") {
    return workspace.isSelected(`ssh:${tab.session.id}`);
  }
  if (tab.kind === "shell") {
    return workspace.isSelected(`shell:${tab.session.id}`);
  }
  return workspace.isSelected(`sftp:${tab.session.id}`);
}

async function activate(tab: WorkspaceTab): Promise<void> {
  if (tab.kind === "ssh") {
    sshSessions.activate(tab.session.id);
    if (route.name !== "hosts") {
      await router.push({ name: "hosts" });
    }
    return;
  }
  if (tab.kind === "shell") {
    shellSessions.activate(tab.session.id);
    if (route.name !== "console") {
      await router.push({ name: "console" });
    }
    return;
  }
  sftp.activate(tab.session.id);
  if (route.name !== "hosts") {
    await router.push({ name: "hosts" });
  }
}

async function closeTab(tab: WorkspaceTab): Promise<void> {
  if (tab.kind === "ssh") {
    await sshSessions.close(tab.session.id);
    return;
  }
  if (tab.kind === "shell") {
    await shellSessions.close(tab.session.id);
    return;
  }
  await sftp.close(tab.session.id);
}

function openMenu(tab: WorkspaceTab, event: MouseEvent): void {
  menuTabKey.value = tab.key;
  menuX.value = event.clientX;
  menuY.value = event.clientY;
}

/** Shift+F10 / the context-menu key: the tab's actions without a mouse. */
function onTabKey(tab: WorkspaceTab, event: KeyboardEvent): void {
  if (event.key === "F2" && tab.kind === "shell") {
    event.preventDefault();
    startRename(tab);
    return;
  }
  if (event.key !== "ContextMenu" && !(event.key === "F10" && event.shiftKey)) {
    return;
  }
  event.preventDefault();
  const rect = (event.currentTarget as HTMLElement).getBoundingClientRect();
  menuTabKey.value = tab.key;
  menuX.value = rect.left;
  menuY.value = rect.bottom;
}

function closeMenu(): void {
  menuTabKey.value = null;
}

function isRenaming(tab: WorkspaceTab): boolean {
  return renamingKey.value === tab.key;
}

function startRename(tab: WorkspaceTab): void {
  if (tab.kind !== "shell") {
    return;
  }
  closeMenu();
  renamingKey.value = tab.key;
  renameDraft.value = tab.session.title;
}

function cancelRename(): void {
  renamingKey.value = null;
}

async function commitRename(): Promise<void> {
  const key = renamingKey.value;
  if (key === null) {
    return;
  }
  const draft = renameDraft.value.trim();
  renamingKey.value = null;
  const tab = tabs.value.find((item) => item.key === key);
  if (tab?.kind !== "shell") {
    return;
  }
  if (draft === "" || draft === tab.session.title) {
    return;
  }
  await shellSessions.rename(tab.session.id, draft);
}

function onRenameKey(event: KeyboardEvent): void {
  // An IME is still composing (Chinese input): Enter picks the candidate,
  // it must not submit a half-typed value.
  if (event.isComposing || event.keyCode === 229) {
    return;
  }
  if (event.key === "Enter") {
    event.preventDefault();
    void commitRename();
    return;
  }
  if (event.key === "Escape") {
    event.preventDefault();
    cancelRename();
  }
}

function renameFromMenu(): void {
  const tab = menuTab.value;
  if (tab === null) {
    return;
  }
  startRename(tab);
}

function onAuxClick(tab: WorkspaceTab, event: MouseEvent): void {
  if (event.button === 1) {
    event.preventDefault();
    void closeTab(tab);
  }
}

function cycle(step: number): void {
  const list = tabs.value;
  if (list.length === 0) {
    return;
  }
  const index = list.findIndex((tab) => isTabActive(tab));
  const from = index < 0 ? (step > 0 ? -1 : 0) : index;
  const next = list[(from + step + list.length) % list.length];
  if (next !== undefined) {
    void activate(next);
  }
}

function onDocumentKey(event: KeyboardEvent): void {
  if (event.key === "Escape" && renamingKey.value !== null) {
    event.stopPropagation();
    cancelRename();
    return;
  }
  if (event.key === "Escape" && pickerOpen.value) {
    event.preventDefault();
    event.stopPropagation();
    // First Escape clears an active search draft; second closes the picker.
    if (pickerQuery.value !== "") {
      pickerQuery.value = "";
      return;
    }
    closePicker();
    return;
  }
  if (!event.ctrlKey || event.key !== "Tab" || event.altKey || event.metaKey) {
    return;
  }
  // A modal dialog owns the keyboard; switching tabs behind it would leave the
  // dialog pointing at a session the operator can no longer see.
  if (tabs.value.length === 0 || document.querySelector('[aria-modal="true"]') !== null) {
    return;
  }
  event.preventDefault();
  cycle(event.shiftKey ? -1 : 1);
}

function onPickerPointerDown(event: Event): void {
  if (addRoot.value?.contains(event.target as Node) !== true) {
    closePicker();
  }
}

function closePicker(): void {
  pickerOpen.value = false;
  document.removeEventListener("pointerdown", onPickerPointerDown, true);
}

async function togglePicker(): Promise<void> {
  if (pickerOpen.value) {
    closePicker();
    return;
  }
  pickerOpen.value = true;
  pickerQuery.value = "";
  document.addEventListener("pointerdown", onPickerPointerDown, true);
  await loadPickerHosts();
  await nextTick();
  pickerSearchEl.value?.focus();
}

/**
 * A failed load used to leave the picker saying 「还没有登记主机」 with no way
 * to try again short of closing and reopening it.
 */
async function loadPickerHosts(): Promise<void> {
  pickerLoading.value = true;
  pickerError.value = null;
  try {
    const result = await api.listHosts({ query: null });
    pickerHosts.value = result.items;
  } catch (caught) {
    pickerError.value = toDaemonError(caught).message;
  } finally {
    pickerLoading.value = false;
  }
}

async function openLocalShell(): Promise<void> {
  if (pickerBusy.value) {
    return;
  }
  pickerBusy.value = true;
  closePicker();
  try {
    await shellSessions.open();
    await router.push({ name: "console" });
  } catch (caught) {
    ui.reportError(toDaemonError(caught), "打开本地控制台失败");
  } finally {
    pickerBusy.value = false;
  }
}

async function openSsh(host: Host): Promise<void> {
  if (pickerBusy.value) {
    return;
  }
  pickerBusy.value = true;
  closePicker();
  try {
    await sshSessions.open(host);
    await router.push({ name: "hosts" });
  } catch (caught) {
    ui.reportError(toDaemonError(caught), `连接「${host.name}」失败`);
  } finally {
    pickerBusy.value = false;
  }
}

async function openSftp(host: Host): Promise<void> {
  if (pickerBusy.value) {
    return;
  }
  pickerBusy.value = true;
  closePicker();
  try {
    await sftp.openForHost(host.id);
    await router.push({ name: "hosts" });
  } catch (caught) {
    ui.reportError(toDaemonError(caught), `打开「${host.name}」的文件管理器失败`);
  } finally {
    pickerBusy.value = false;
  }
}

function goHosts(): void {
  closePicker();
  // Already on hosts: with sessions open the drawer; without, the fullscreen
  // registry is already visible — a push would be a no-op.
  if (route.name === "hosts") {
    if (sshSessions.sessions.length > 0 || sftp.tabSessions.length > 0) {
      hostsDrawer.openDrawer();
    }
    return;
  }
  void router.push({ name: "hosts" });
}

function reconnectSession(): void {
  if (menuSsh.value !== null) {
    void sshSessions.reconnect(menuSsh.value.id);
    return;
  }
  if (menuShell.value !== null) {
    void shellSessions.reconnect(menuShell.value.id);
    return;
  }
  if (menuSftp.value !== null) {
    void sftp.reconnect(menuSftp.value.id);
  }
}

function duplicateSession(): void {
  if (menuSsh.value !== null) {
    void sshSessions.duplicate(menuSsh.value.id);
    return;
  }
  if (menuShell.value !== null) {
    void shellSessions.duplicate(menuShell.value.id);
    return;
  }
  if (menuSftp.value !== null) {
    void sftp.duplicate(menuSftp.value.id);
  }
}

async function openFileManager(): Promise<void> {
  const session = menuSsh.value;
  if (session === null) {
    return;
  }
  const cwd = sshSessions.cwdOf(session.id);
  try {
    await sftp.openForHost(session.hostId, cwd);
  } catch (caught) {
    ui.reportError(toDaemonError(caught), `打开「${session.hostName}」的文件管理器失败`);
    return;
  }
  await router.push({ name: "hosts" });
}

async function openTerminalFromFiles(): Promise<void> {
  const tab = menuTab.value;
  if (tab?.kind !== "sftp") {
    return;
  }
  try {
    await sshSessions.openForHost(tab.session.hostId);
    await router.push({ name: "hosts" });
  } catch (caught) {
    ui.reportError(toDaemonError(caught), `连接「${tab.session.hostName}」失败`);
  }
}

function closeMenuTab(): void {
  const tab = menuTab.value;
  if (tab === undefined || tab === null) {
    return;
  }
  void closeTab(tab);
}

function onTabListKey(event: KeyboardEvent): void {
  if (event.key !== "ArrowLeft" && event.key !== "ArrowRight") {
    return;
  }
  if (tabs.value.length === 0) {
    return;
  }
  event.preventDefault();
  cycle(event.key === "ArrowRight" ? 1 : -1);
}

function syncSelectionToRoute(): void {
  if (route.name === "console") {
    const id = shellSessions.activeSessionId;
    if (id !== null) {
      workspace.select(`shell:${id}`);
    }
    return;
  }
  if (route.name !== "hosts") {
    return;
  }
  const key = workspace.selectedKey;
  if (key?.startsWith("sftp:")) {
    const id = key.slice("sftp:".length);
    if (sftp.tabSessions.some((session) => session.id === id)) {
      return;
    }
  }
  if (key?.startsWith("ssh:")) {
    const id = key.slice("ssh:".length);
    if (sshSessions.sessions.some((session) => session.id === id)) {
      return;
    }
  }
  if (sshSessions.activeSessionId !== null) {
    workspace.select(`ssh:${sshSessions.activeSessionId}`);
    return;
  }
  if (sftp.activeSessionId !== null && sftp.isTabbed(sftp.activeSessionId)) {
    workspace.select(`sftp:${sftp.activeSessionId}`);
  }
}

watch(
  () => [route.name, shellSessions.activeSessionId, sshSessions.activeSessionId, sftp.activeSessionId],
  syncSelectionToRoute,
);

watch(stripKind, () => {
  if (pickerOpen.value) {
    closePicker();
  }
  if (renamingKey.value !== null) {
    cancelRename();
  }
});

watch(isTerminalWorkspace, (onTerminal) => {
  if (!onTerminal) {
    shortcutsOpen.value = false;
  }
});

watch(renamingKey, async (key) => {
  if (key === null) {
    return;
  }
  await nextTick();
  const input = tabListEl.value?.querySelector(".workspace-tab-rename-input");
  if (input instanceof HTMLInputElement) {
    input.focus();
    input.select();
  }
});

watch(
  () => [
    sshSessions.activeSessionId,
    shellSessions.activeSessionId,
    sftp.activeSessionId,
    route.name,
    tabs.value.map((tab) => tab.key).join("\n"),
  ],
  async () => {
    await nextTick();
    const active = tabs.value.find((tab) => isTabActive(tab));
    if (active === undefined || tabListEl.value === null) {
      return;
    }
    const button = tabListEl.value.querySelector(`[data-tab-key="${active.key}"]`);
    if (button instanceof HTMLElement) {
      button.scrollIntoView({ inline: "nearest", block: "nearest" });
    }
  },
);

onMounted(() => {
  document.addEventListener("keydown", onDocumentKey, true);
  void sshSessions.ensureLoaded();
  void shellSessions.ensureLoaded();
  void sftp.ensureLoaded();
});

onBeforeUnmount(() => {
  document.removeEventListener("keydown", onDocumentKey, true);
  document.removeEventListener("pointerdown", onPickerPointerDown, true);
});
</script>

<template>
  <div class="workspace-bar">
    <div class="workspace-sessions">
      <div
        ref="tabListEl"
        class="workspace-tablist"
        role="tablist"
        :aria-label="stripKind === 'local' ? '本地控制台标签' : '工作区标签'"
        @keydown="onTabListKey"
      >
      <div
        v-for="tab in tabs"
        :key="tab.key"
        class="workspace-tab"
        :class="{ 'workspace-tab--active': isTabActive(tab) }"
        :data-tab-key="tab.key"
        @contextmenu.prevent="openMenu(tab, $event)"
        @auxclick="onAuxClick(tab, $event)"
      >
        <form
          v-if="isRenaming(tab)"
          class="workspace-tab-main workspace-tab-rename"
          @submit.prevent="commitRename"
        >
          <span class="state-dot" :data-variant="stateVariant(tab.session.state)"></span>
          <AppIcon class="tab-kind" name="terminal" />
          <input
            v-model="renameDraft"
            class="workspace-tab-rename-input"
            type="text"
            maxlength="64"
            :aria-label="`重命名控制台 ${tabLabel(tab)}`"
            @keydown="onRenameKey"
            @blur="commitRename"
          />
        </form>
        <button
          v-else
          type="button"
          class="workspace-tab-main"
          role="tab"
          :aria-selected="isTabActive(tab)"
          :tabindex="isTabActive(tab) ? 0 : -1"
          :title="tab.kind === 'shell' ? `${tabTitle(tab)}（双击重命名）` : tabTitle(tab)"
          @click="activate(tab)"
          @dblclick.prevent="startRename(tab)"
          @keydown="onTabKey(tab, $event)"
        >
          <span class="state-dot" :data-variant="stateVariant(tab.session.state)"></span>
          <AppIcon v-if="tab.kind === 'sftp'" class="tab-kind" name="files" />
          <AppIcon v-else-if="tab.kind === 'shell'" class="tab-kind" name="terminal" />
          <span class="workspace-tab-name">{{ tabLabel(tab) }}</span>
        </button>
        <button
          type="button"
          class="workspace-tab-close"
          :aria-label="closeLabel(tab)"
          @click.stop="closeTab(tab)"
        >
          ×
        </button>
      </div>
    </div>

    <div v-if="canAddSession" ref="addRoot" class="workspace-add">
      <button
        v-if="stripKind === 'local'"
        type="button"
        class="workspace-add-button"
        aria-label="新建本地控制台"
        title="新建本地控制台"
        :disabled="pickerBusy"
        @click="openLocalShell"
      >
        +
      </button>
      <button
        v-else
        type="button"
        class="workspace-add-button"
        aria-label="新建会话"
        title="新建会话"
        aria-haspopup="menu"
        :aria-expanded="pickerOpen"
        @click="togglePicker"
      >
        +
      </button>
      <Transition name="menu">
        <div
          v-if="pickerOpen && stripKind === 'remote'"
          class="workspace-picker"
          role="menu"
          aria-label="新建会话"
        >
          <div class="picker-search">
            <label class="visually-hidden" for="workspace-host-search">搜索主机</label>
            <input
              id="workspace-host-search"
              ref="pickerSearchEl"
              v-model="pickerQuery"
              class="input"
              type="search"
              placeholder="搜索主机"
            />
          </div>
          <p v-if="pickerLoading" class="picker-empty muted">加载主机…</p>
          <p v-else-if="pickerError !== null" class="picker-empty" role="alert">
            加载主机列表失败：{{ pickerError }}
            <button type="button" class="button button--small" @click="loadPickerHosts">重试</button>
          </p>
          <p v-else-if="pickerHosts.length === 0" class="picker-empty muted">
            还没有登记主机。关闭后可在主机列表里新增。
          </p>
          <p v-else-if="pickerGroups.length === 0" class="picker-empty muted">没有符合条件的主机</p>
          <div v-else class="picker-list">
            <template v-for="section in pickerGroups" :key="section.group || '·'">
              <p v-if="pickerGroups.length > 1 || section.group !== ''" class="picker-group">
                {{ section.group === "" ? "未分组" : section.group }}
              </p>
              <div v-for="host in section.hosts" :key="host.id" class="picker-row">
                <button
                  type="button"
                  role="menuitem"
                  class="picker-host"
                  :title="`${host.username}@${host.address}:${host.port}`"
                  :disabled="pickerBusy"
                  @click="openSsh(host)"
                >
                  <span class="picker-host-name">{{ host.name }}</span>
                  <span class="picker-host-endpoint muted">
                    {{ host.username }}@{{ host.address }}:{{ host.port }}
                  </span>
                </button>
                <button
                  type="button"
                  class="picker-files"
                  :aria-label="`打开「${host.name}」的文件管理`"
                  :title="`打开「${host.name}」的文件管理`"
                  :disabled="pickerBusy"
                  @click="openSftp(host)"
                >
                  <AppIcon name="files" />
                </button>
              </div>
            </template>
          </div>
          <div class="picker-footer">
            <button type="button" role="menuitem" class="menu-item" @click="goHosts">
              管理主机…
            </button>
          </div>
        </div>
      </Transition>
    </div>
    </div>

    <div
      class="workspace-drag"
      data-tauri-drag-region="deep"
      aria-hidden="true"
    ></div>

    <div class="workspace-actions">
      <button
        v-if="showHostsDrawerButton"
        type="button"
        class="button button--ghost button--small hosts-drawer-trigger"
        data-hosts-drawer-trigger
        aria-haspopup="dialog"
        aria-controls="hosts-drawer"
        aria-label="主机"
        :aria-expanded="hostsDrawer.open"
        title="主机列表"
        @click="hostsDrawer.toggle()"
      >
        <AppIcon name="hosts" />
        主机
      </button>
      <button
        v-if="isTerminalWorkspace"
        type="button"
        class="button button--ghost button--small"
        aria-label="终端配色"
        :title="paletteHint"
        @click="paletteOpen = true"
      >
        配色
      </button>
      <button
        v-if="isTerminalWorkspace"
        type="button"
        class="button button--ghost button--small"
        aria-label="终端快捷键"
        :title="shortcutHint"
        @click="shortcutsOpen = true"
      >
        快捷键
      </button>
    </div>

    <WindowControls v-if="desktop" />

    <ContextMenu
      :open="menuTab !== null"
      :x="menuX"
      :y="menuY"
      :label="`会话「${menuTab === null ? '' : tabLabel(menuTab)}」的操作`"
      @close="closeMenu"
    >
      <template v-if="menuTab?.kind === 'ssh'">
        <button
          v-if="canReconnect"
          type="button"
          role="menuitem"
          class="menu-item"
          @click="reconnectSession"
        >
          连接
        </button>
        <button type="button" role="menuitem" class="menu-item" @click="duplicateSession">
          复制
        </button>
        <button type="button" role="menuitem" class="menu-item" @click="openFileManager">
          文件管理
        </button>
      </template>
      <template v-else-if="menuTab?.kind === 'shell'">
        <button
          v-if="canReconnect"
          type="button"
          role="menuitem"
          class="menu-item"
          @click="reconnectSession"
        >
          连接
        </button>
        <button type="button" role="menuitem" class="menu-item" @click="duplicateSession">
          复制
        </button>
        <button type="button" role="menuitem" class="menu-item" @click="renameFromMenu">
          重命名
        </button>
      </template>
      <template v-else-if="menuTab?.kind === 'sftp'">
        <button
          v-if="canReconnect"
          type="button"
          role="menuitem"
          class="menu-item"
          @click="reconnectSession"
        >
          连接
        </button>
        <button type="button" role="menuitem" class="menu-item" @click="duplicateSession">
          复制
        </button>
        <button type="button" role="menuitem" class="menu-item" @click="openTerminalFromFiles">
          打开终端
        </button>
      </template>
      <div class="menu-separator" role="separator"></div>
      <button
        type="button"
        role="menuitem"
        class="menu-item menu-item--danger"
        @click="closeMenuTab"
      >
        关闭
      </button>
    </ContextMenu>

    <TerminalShortcutsDialog :open="shortcutsOpen" @close="shortcutsOpen = false" />
    <TerminalPaletteDialog
      :open="paletteOpen"
      :scope="paletteScope"
      @close="paletteOpen = false"
    />
  </div>
</template>

<style scoped>
.workspace-bar {
  display: flex;
  align-items: stretch;
  height: calc(26px + var(--space-2) * 2);
  min-width: 0;
  background: var(--surface-sunken);
}

/* Only as wide as the tabs and the +. `flex: 1` used to eat the empty titlebar
   so the space next to + looked draggable and was not. */
.workspace-sessions {
  display: flex;
  flex: 0 1 auto;
  min-width: 0;
}

.workspace-tablist {
  display: flex;
  flex: 0 1 auto;
  min-width: 0;
  overflow-x: auto;
  overflow-y: hidden;
  scrollbar-width: thin;
}

.workspace-tab {
  display: flex;
  flex: none;
  align-items: center;
  max-width: 200px;
  min-width: 88px;
  color: var(--text-muted);
  background: transparent;
  -webkit-app-region: no-drag;
  transition:
    color var(--transition),
    background var(--transition);
}

.workspace-tab:hover {
  color: var(--text-default);
  background: var(--surface-hover);
}

.workspace-tab--active {
  color: var(--state-running);
  background: var(--surface-app);
  box-shadow: inset 0 -2px 0 var(--state-running);
}

.workspace-tab-main {
  display: flex;
  flex: 1;
  align-items: center;
  gap: var(--space-1);
  min-width: 0;
  height: 100%;
  padding: 0 var(--space-1) 0 var(--space-2);
  border: none;
  background: transparent;
  color: inherit;
  font-size: 12px;
  font-weight: 600;
  cursor: pointer;
}

.workspace-tab-name {
  min-width: 0;
  overflow: hidden;
  white-space: nowrap;
  text-overflow: ellipsis;
}

.workspace-tab-rename {
  cursor: default;
}

.workspace-tab-rename-input {
  min-width: 0;
  width: 100%;
  height: 20px;
  min-height: 0;
  padding: 0 4px;
  border: 1px solid var(--line-strong);
  border-radius: var(--radius-sm);
  background: var(--surface-app);
  color: inherit;
  font: inherit;
  font-weight: 600;
}

.tab-kind {
  flex: none;
  width: 14px;
  height: 14px;
}

.state-dot {
  flex: none;
  width: 7px;
  height: 7px;
  border-radius: 50%;
}

.state-dot[data-variant="running"] {
  background: var(--state-running);
}

.state-dot[data-variant="warn"] {
  background: var(--state-warn);
}

.state-dot[data-variant="idle"] {
  background: var(--state-idle);
}

.state-dot[data-variant="error"] {
  background: var(--state-error);
}

.workspace-tab-close {
  display: grid;
  flex: none;
  place-items: center;
  width: 18px;
  height: 18px;
  -webkit-app-region: no-drag;
  margin-right: var(--space-1);
  border: none;
  border-radius: var(--radius-sm);
  background: transparent;
  color: var(--text-muted);
  opacity: 0;
  font-size: 13px;
  line-height: 1;
  cursor: pointer;
  transition:
    color var(--transition),
    background var(--transition),
    opacity var(--transition);
}

.workspace-tab:hover .workspace-tab-close,
.workspace-tab--active .workspace-tab-close,
.workspace-tab-close:focus-visible {
  opacity: 1;
}

.workspace-tab-close:hover {
  color: var(--state-error);
  background: var(--surface-hover);
}

.workspace-add {
  position: relative;
  display: flex;
  flex: none;
  align-items: stretch;
  -webkit-app-region: no-drag;
}

.workspace-add-button {
  width: 32px;
  border: none;
  background: transparent;
  color: var(--text-muted);
  font-size: 18px;
  line-height: 1;
  cursor: pointer;
  transition:
    color var(--transition),
    background var(--transition);
}

.workspace-add-button:hover,
.workspace-add-button[aria-expanded="true"] {
  color: var(--text-strong);
  background: var(--surface-hover);
}

.workspace-picker {
  position: absolute;
  top: calc(100% + var(--space-1));
  left: 0;
  z-index: 20;
  display: grid;
  width: 280px;
  max-height: min(420px, calc(100vh - 80px));
  padding: var(--space-2);
  overflow: hidden;
  border: none;
  border-radius: var(--radius-md);
  background: var(--surface-raised);
  box-shadow: var(--shadow-md);
  grid-template-rows: auto minmax(0, 1fr) auto;
}

.picker-search {
  padding-bottom: var(--space-2);
}

.picker-list {
  min-height: 0;
  overflow-y: auto;
}

.picker-group {
  padding: var(--space-1) var(--space-2);
  color: var(--text-muted);
  font-size: 11px;
  font-weight: 700;
  letter-spacing: 0.06em;
  text-transform: uppercase;
}

.picker-row {
  display: flex;
  align-items: stretch;
  gap: 2px;
}

.picker-host {
  display: grid;
  flex: 1;
  min-width: 0;
  padding: var(--space-1) var(--space-2);
  border: none;
  border-radius: var(--radius-sm);
  background: transparent;
  color: var(--text-default);
  text-align: left;
  cursor: pointer;
}

.picker-host:hover,
.picker-files:hover {
  background: var(--surface-hover);
}

.picker-host-name {
  overflow: hidden;
  font-size: 12px;
  font-weight: 600;
  white-space: nowrap;
  text-overflow: ellipsis;
}

.picker-host-endpoint {
  overflow: hidden;
  font-size: 11px;
  white-space: nowrap;
  text-overflow: ellipsis;
}

.picker-files {
  display: grid;
  flex: none;
  place-items: center;
  width: 30px;
  border: none;
  border-radius: var(--radius-sm);
  background: transparent;
  color: var(--text-muted);
  cursor: pointer;
}

.picker-empty {
  padding: var(--space-3) var(--space-2);
  font-size: 12px;
}

.picker-footer {
  margin-top: var(--space-1);
  padding-top: var(--space-1);
}

.workspace-drag {
  flex: 1 0 24px;
  min-width: 24px;
  align-self: stretch;
  user-select: none;
}

.workspace-actions {
  display: flex;
  flex: none;
  align-items: center;
  gap: var(--space-1);
  padding: 0 var(--space-2);
  -webkit-app-region: no-drag;
}

.hosts-drawer-trigger {
  display: inline-flex;
  align-items: center;
  gap: var(--space-1);
}

.menu-enter-active {
  transition:
    opacity var(--duration-2) var(--ease-out),
    transform var(--duration-2) var(--ease-out);
}

.menu-leave-active {
  transition:
    opacity var(--duration-1) var(--ease-in),
    transform var(--duration-1) var(--ease-in);
}

.menu-enter-from,
.menu-leave-to {
  opacity: 0;
  transform: translateY(-4px);
}
</style>
