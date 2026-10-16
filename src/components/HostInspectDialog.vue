<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, reactive, ref, watch } from "vue";
import { useDialogFocus } from "../composables/dialogFocus";

import { daemonErrorMessage, toDaemonError } from "../api/errors";
import type { HostConnection, HostProcess, SshSessionInfo } from "../api/generated";
import {
  CONN_COLUMNS,
  CONN_WIDTH_MIN,
  INSPECT_COL_MAX_WIDTH,
  INSPECT_FRAME_MIN_WIDTH,
  INSPECT_RESIZE_EDGES,
  INSPECT_RESIZE_STEP,
  PROC_WIDTH_MIN,
  useInspectConnWidths,
  useInspectDialogFrame,
  useInspectProcWidths,
  type ConnWidthId,
  type InspectResizeEdge,
  type ProcWidthId,
} from "../composables/inspectDialogLayout";
import { useHostMonitorStore } from "../stores/hostMonitor";
import { useNotifyChannelsStore } from "../stores/notifyChannels";
import { useSftpStore } from "../stores/sftp";
import { useUiStore } from "../stores/ui";
import {
  formatAsOf,
  formatPercentMilli,
  formatProcessMem,
  formatProcessStart,
} from "../utils/hostMonitor";
import { parentDir, processCapabilities } from "../utils/processActions";
import ConfirmDialog from "./ConfirmDialog.vue";
import ContainerDetailPane from "./ContainerDetailPane.vue";
import MenuButton from "./MenuButton.vue";
import ProcessDetailPane from "./ProcessDetailPane.vue";

const props = defineProps<{
  open: boolean;
  session: SshSessionInfo;
  tab: "processes" | "connections";
}>();
const emit = defineEmits<{ close: [] }>();

type ProcCol = "kind" | "name" | "pid" | "user" | "state" | "cpu" | "mem" | "start" | "command";

const COLUMNS: { id: ProcCol; label: string }[] = [
  { id: "kind", label: "类型" },
  { id: "name", label: "名称" },
  { id: "pid", label: "PID" },
  { id: "user", label: "USER" },
  { id: "state", label: "STAT" },
  { id: "cpu", label: "CPU" },
  { id: "mem", label: "MEM" },
  { id: "start", label: "START" },
  { id: "command", label: "CMD" },
];

const AUTO_REFRESH_MS = 3_000;
const COLUMNS_KEY = "pc.inspect.proc.columns";

const monitor = useHostMonitorStore();
const channels = useNotifyChannelsStore();
const sftp = useSftpStore();
const ui = useUiStore();
const query = ref("");
const socketPid = ref<number | null>(null);
const currentTab = ref(props.tab);
const killing = ref<HostProcess | null>(null);
const killSignal = ref<"TERM" | "KILL">("TERM");
const killBusy = ref(false);
type ControlKind = "restart" | "stop" | "reload" | "container-restart" | "container-stop";
const controlAsk = ref<ControlKind | null>(null);
const controlBusy = ref(false);
const autoRefresh = ref(true);
const selected = ref<Set<number>>(new Set());
const sortKey = ref<ProcCol>("cpu");
const sortDir = ref<"asc" | "desc">("desc");
const hidden = ref<Set<ProcCol>>(readHidden());
let refreshTimer: number | null = null;

const frame = reactive(useInspectDialogFrame());
const procCols = reactive(useInspectProcWidths());
const connCols = reactive(useInspectConnWidths());

const visibleColumns = computed(() => COLUMNS.filter((column) => !hidden.value.has(column.id)));
const procTableWidth = computed(() =>
  procCols.sum(["check", ...visibleColumns.value.map((column) => column.id), "actions"]),
);
const connTableWidth = computed(() => connCols.sum(CONN_COLUMNS.map((column) => column.id)));
const colResizing = computed(() => procCols.resizing !== null || connCols.resizing !== null);
const asOfLabel = computed(() => formatAsOf(monitor.inspectAsOf));
const filteredProcesses = computed(() =>
  sortProcesses(filterProcesses(monitor.processes, query.value), sortKey.value, sortDir.value),
);
const filteredConnections = computed(() =>
  filterConnections(monitor.connections, query.value, socketPid.value),
);
const socketFocusLabel = computed(() => {
  const pid = socketPid.value;
  if (pid === null) {
    return "";
  }
  const label = monitor.processDetails?.process.label;
  return label ? `PID ${pid}（${label}）` : `PID ${pid}`;
});
const allSelected = computed(
  () =>
    filteredProcesses.value.length > 0 &&
    filteredProcesses.value.every((item) => selected.value.has(item.pid)),
);

watch(
  () => [props.open, props.tab, props.session.id] as const,
  ([open, tab, sessionId]) => {
    if (!open) {
      stopAutoRefresh();
      monitor.clearProcessDetails();
      return;
    }
    currentTab.value = tab;
    query.value = "";
    socketPid.value = null;
    selected.value = new Set();
    void reload(sessionId, tab);
    void monitor.loadWatches(sessionId);
    void channels.ensureLoaded();
    syncAutoRefresh();
  },
  { immediate: true },
);

watch([autoRefresh, currentTab], () => {
  if (props.open) {
    syncAutoRefresh();
  }
});

watch(
  () => props.open,
  (open) => {
    if (open) {
      frame.place();
    }
  },
  { immediate: true },
);

function requestClose(): void {
  // Nested confirm overlays own Escape/backdrop; do not dismiss under them.
  if (killing.value !== null || controlAsk.value !== null || killBusy.value || controlBusy.value) {
    return;
  }
  emit("close");
}

function onDialogKeydown(event: KeyboardEvent): void {
  if (!props.open) {
    return;
  }
  if (killing.value !== null || controlAsk.value !== null) {
    return;
  }
  if (event.key !== "Escape") {
    return;
  }
  event.preventDefault();
  event.stopPropagation();
  // First Escape clears the search draft; second closes the dialog.
  if (query.value !== "") {
    query.value = "";
    return;
  }
  requestClose();
}

onMounted(() => {
  window.addEventListener("resize", frame.clampInViewport);
  document.addEventListener("keydown", onDialogKeydown, true);
});

onBeforeUnmount(() => {
  window.removeEventListener("resize", frame.clampInViewport);
  document.removeEventListener("keydown", onDialogKeydown, true);
  stopAutoRefresh();
});

function readHidden(): Set<ProcCol> {
  try {
    const raw = window.localStorage.getItem(COLUMNS_KEY);
    if (raw === null) {
      return new Set();
    }
    const parsed: unknown = JSON.parse(raw);
    if (!Array.isArray(parsed)) {
      return new Set();
    }
    return new Set(parsed.filter((item): item is ProcCol => COLUMNS.some((column) => column.id === item)));
  } catch {
    return new Set();
  }
}

function writeHidden(): void {
  window.localStorage.setItem(COLUMNS_KEY, JSON.stringify([...hidden.value]));
}

function capturePointer(event: PointerEvent): void {
  const target = event.currentTarget;
  if (!(target instanceof Element) || typeof target.setPointerCapture !== "function") {
    return;
  }
  try {
    target.setPointerCapture(event.pointerId);
  } catch {
    // happy-dom and some browsers refuse capture on a detached node.
  }
}

function releasePointer(event: PointerEvent): void {
  const target = event.currentTarget;
  if (!(target instanceof Element) || typeof target.releasePointerCapture !== "function") {
    return;
  }
  try {
    if (typeof target.hasPointerCapture !== "function" || target.hasPointerCapture(event.pointerId)) {
      target.releasePointerCapture(event.pointerId);
    }
  } catch {
    // Capture is optional; the drag already ended.
  }
}

function onFrameDown(edge: InspectResizeEdge, event: PointerEvent): void {
  if (event.button !== 0) {
    return;
  }
  capturePointer(event);
  frame.beginResize(edge, event.clientX, event.clientY);
  event.preventDefault();
}

function onFrameMove(event: PointerEvent): void {
  if (!frame.resizing) {
    return;
  }
  frame.moveResize(event.clientX, event.clientY);
}

function onFrameUp(event: PointerEvent): void {
  if (!frame.resizing) {
    return;
  }
  releasePointer(event);
  frame.endResize();
}

function onFrameKey(event: KeyboardEvent): void {
  switch (event.key) {
    case "ArrowRight":
      frame.resizeBy(INSPECT_RESIZE_STEP, 0);
      break;
    case "ArrowLeft":
      frame.resizeBy(-INSPECT_RESIZE_STEP, 0);
      break;
    case "ArrowDown":
      frame.resizeBy(0, INSPECT_RESIZE_STEP);
      break;
    case "ArrowUp":
      frame.resizeBy(0, -INSPECT_RESIZE_STEP);
      break;
    case "Home":
      frame.reset();
      break;
    case "End":
      frame.resizeBy(window.innerWidth, window.innerHeight);
      break;
    default:
      return;
  }
  event.preventDefault();
}

function frameResizeLabel(edge: InspectResizeEdge): string {
  if (edge === "e" || edge === "w") {
    return "调整窗口宽度";
  }
  if (edge === "n" || edge === "s") {
    return "调整窗口高度";
  }
  return "调整窗口大小";
}

function onProcColDown(id: ProcWidthId, event: PointerEvent): void {
  if (event.button !== 0) {
    return;
  }
  capturePointer(event);
  procCols.beginResize(id, event.clientX);
  event.preventDefault();
}

function onConnColDown(id: ConnWidthId, event: PointerEvent): void {
  if (event.button !== 0) {
    return;
  }
  capturePointer(event);
  connCols.beginResize(id, event.clientX);
  event.preventDefault();
}

function onProcColMove(event: PointerEvent): void {
  if (procCols.resizing === null) {
    return;
  }
  procCols.moveResize(event.clientX);
}

function onConnColMove(event: PointerEvent): void {
  if (connCols.resizing === null) {
    return;
  }
  connCols.moveResize(event.clientX);
}

function onProcColUp(event: PointerEvent): void {
  if (procCols.resizing === null) {
    return;
  }
  releasePointer(event);
  procCols.endResize();
}

function onConnColUp(event: PointerEvent): void {
  if (connCols.resizing === null) {
    return;
  }
  releasePointer(event);
  connCols.endResize();
}

function onProcColKey(id: ProcWidthId, event: KeyboardEvent): void {
  switch (event.key) {
    case "ArrowLeft":
      procCols.resizeBy(id, -INSPECT_RESIZE_STEP);
      break;
    case "ArrowRight":
      procCols.resizeBy(id, INSPECT_RESIZE_STEP);
      break;
    case "Home":
      procCols.reset(id);
      break;
    default:
      return;
  }
  event.preventDefault();
}

function onConnColKey(id: ConnWidthId, event: KeyboardEvent): void {
  switch (event.key) {
    case "ArrowLeft":
      connCols.resizeBy(id, -INSPECT_RESIZE_STEP);
      break;
    case "ArrowRight":
      connCols.resizeBy(id, INSPECT_RESIZE_STEP);
      break;
    case "Home":
      connCols.reset(id);
      break;
    default:
      return;
  }
  event.preventDefault();
}

function toggleColumn(id: ProcCol): void {
  const next = new Set(hidden.value);
  if (next.has(id)) {
    next.delete(id);
  } else if (visibleColumns.value.length > 1) {
    next.add(id);
  }
  hidden.value = next;
  writeHidden();
}

function columnOn(id: ProcCol): boolean {
  return !hidden.value.has(id);
}

function switchTab(tab: "processes" | "connections"): void {
  currentTab.value = tab;
  selected.value = new Set();
  if (tab === "processes") {
    socketPid.value = null;
  }
  void reload(props.session.id, tab);
}

async function reload(sessionId: string, tab = currentTab.value): Promise<void> {
  if (tab === "processes") {
    await monitor.loadProcesses(sessionId);
  } else {
    await monitor.loadConnections(sessionId);
  }
}

function syncAutoRefresh(): void {
  stopAutoRefresh();
  if (!autoRefresh.value || currentTab.value !== "processes") {
    return;
  }
  refreshTimer = window.setInterval(() => {
    void monitor.loadProcesses(props.session.id);
  }, AUTO_REFRESH_MS);
}

function stopAutoRefresh(): void {
  if (refreshTimer !== null) {
    window.clearInterval(refreshTimer);
    refreshTimer = null;
  }
}

function toggleSort(key: ProcCol): void {
  if (sortKey.value === key) {
    sortDir.value = sortDir.value === "desc" ? "asc" : "desc";
    return;
  }
  sortKey.value = key;
  sortDir.value = key === "cpu" || key === "mem" ? "desc" : "asc";
}

function sortMark(key: ProcCol): string {
  if (sortKey.value !== key) {
    return "↕";
  }
  return sortDir.value === "desc" ? "↓" : "↑";
}

function toggleAll(): void {
  if (allSelected.value) {
    selected.value = new Set();
    return;
  }
  selected.value = new Set(filteredProcesses.value.map((item) => item.pid));
}

function togglePid(pid: number): void {
  const next = new Set(selected.value);
  if (next.has(pid)) {
    next.delete(pid);
  } else {
    next.add(pid);
  }
  selected.value = next;
}

function stateBadge(state: string): string {
  return state.trim().charAt(0).toUpperCase() || "?";
}

/**
 * What the 名称 column shows for a row. A container is identified by its image
 * — that is what an operator asked for and what tells `nginx:1.25` from
 * `redis:7` at a glance — with the container's own name alongside to tell two
 * instances of one image apart. Anything else is called by its name, or
 * failing that by what it runs, so the column is never blank for a process
 * that has a command line.
 */
function rowName(process: HostProcess): { primary: string; secondary: string | null } {
  if (process.containerId !== null && process.image !== null) {
    return {
      primary: process.image,
      secondary: process.name !== null && process.name !== process.image ? process.name : null,
    };
  }
  const primary = process.name ?? process.program ?? "";
  const secondary =
    process.name !== null && process.program !== null && process.program !== process.name
      ? process.program
      : null;
  return { primary, secondary };
}

function rowNameTitle(process: HostProcess): string {
  const { primary, secondary } = rowName(process);
  return secondary === null ? primary : `${primary} · ${secondary}`;
}

/** Only worth saying while the column actually has containers missing names. */
const runtimeNotice = computed(() => {
  const notice = monitor.runtimeNotice;
  if (notice === null) {
    return null;
  }
  return monitor.processes.some((item) => item.containerId !== null && item.image === null)
    ? notice
    : null;
});

function openDetails(process: HostProcess): void {
  void monitor.inspectProcess(
    props.session.id,
    process.pid,
    process.label,
    process.name,
    process.program,
    process.image,
  );
}

function requestRestart(): void {
  controlAsk.value = "restart";
}

function requestStop(): void {
  controlAsk.value = "stop";
}

function requestReload(): void {
  controlAsk.value = "reload";
}

function requestContainerRestart(): void {
  controlAsk.value = "container-restart";
}

function requestContainerStop(): void {
  controlAsk.value = "container-stop";
}

function requestPaneKill(signal: "TERM" | "KILL"): void {
  const process = monitor.processDetails?.process;
  if (process) {
    requestKill(process, signal);
  }
}

function openContainer(containerId: string): void {
  void monitor.inspectContainer(props.session.id, containerId);
}

function openMember(process: HostProcess): void {
  void monitor.inspectProcess(
    props.session.id,
    process.pid,
    process.label,
    process.name,
    process.program,
    process.image,
  );
}

function showConnections(pid: number): void {
  socketPid.value = pid;
  query.value = "";
  switchTab("connections");
}

function showAllSockets(): void {
  socketPid.value = null;
  switchTab("connections");
}

function connectionState(item: HostConnection): string {
  if (item.listen) {
    return "监听中";
  }
  const state = item.state.toUpperCase();
  if (state === "ESTABLISHED" || state === "ESTAB") {
    return "已连上";
  }
  if (state === "TIME-WAIT" || state === "TIME_WAIT") {
    return "刚断开";
  }
  return item.state;
}

async function openRemotePath(path: string): Promise<void> {
  try {
    await sftp.openForHost(props.session.hostId, parentDir(path));
    ui.notify("success", `已打开 ${parentDir(path)}`);
    emit("close");
  } catch (caught) {
    ui.notify("error", daemonErrorMessage(toDaemonError(caught)));
  }
}

const controlTitle = computed(() => {
  switch (controlAsk.value) {
    case "container-restart":
      return "重启容器";
    case "container-stop":
      return "停止容器";
    case "stop":
      return "停止应用";
    case "reload":
      return "重载配置";
    default:
      return "重启进程";
  }
});

const controlMessage = computed(() => {
  if (controlAsk.value === "container-restart" || controlAsk.value === "container-stop") {
    const name = monitor.containerDetails?.name || monitor.containerDetails?.id || "";
    return controlAsk.value === "container-stop" ? `停止容器 ${name}？` : `重启容器 ${name}？`;
  }
  const pid = monitor.processDetails?.process.pid ?? monitor.processDetailsPid ?? "";
  const label = monitor.processDetails?.process.label ?? monitor.processDetailsLabel ?? "";
  if (controlAsk.value === "stop") {
    return `停止 PID ${pid}（${label}）？`;
  }
  if (controlAsk.value === "reload") {
    return `重载 PID ${pid}（${label}）的配置？`;
  }
  return `重启 PID ${pid}（${label}）？`;
});

const controlHint = computed(() => {
  if (controlAsk.value === "container-restart") {
    const id = monitor.containerDetails?.id;
    return id
      ? `将执行 docker/podman restart ${id}，容器内全部进程都会一起重启。`
      : "将重启该容器。";
  }
  if (controlAsk.value === "container-stop") {
    const id = monitor.containerDetails?.id;
    return id ? `将执行 docker/podman stop ${id}。` : "将停止该容器。";
  }
  const process = monitor.processDetails?.process;
  if (!process) {
    return "";
  }
  const caps = processCapabilities(process);
  if (controlAsk.value === "stop") {
    return caps.stopHint;
  }
  if (controlAsk.value === "reload") {
    return caps.reloadHint ?? "将重载该服务的配置。";
  }
  return caps.restartHint;
});

const controlLabel = computed(() => {
  switch (controlAsk.value) {
    case "stop":
    case "container-stop":
      return "停止";
    case "reload":
      return "重载";
    default:
      return "重启";
  }
});

async function confirmControl(): Promise<void> {
  const action = controlAsk.value;
  if (action === null) {
    return;
  }
  controlBusy.value = true;
  try {
    if (action === "container-restart" || action === "container-stop") {
      const id = monitor.containerDetails?.id;
      if (!id) {
        return;
      }
      const ok =
        action === "container-stop"
          ? await monitor.stopContainer(props.session.id, id)
          : await monitor.restartContainer(props.session.id, id);
      if (ok) {
        ui.notify("success", action === "container-stop" ? `已停止容器 ${id}` : `已重启容器 ${id}`);
        controlAsk.value = null;
      }
      return;
    }
    const pid = monitor.processDetails?.process.pid ?? monitor.processDetailsPid;
    if (pid === null) {
      return;
    }
    const ok =
      action === "stop"
        ? await monitor.stopProcess(props.session.id, pid)
        : action === "reload"
          ? await monitor.reloadProcess(props.session.id, pid)
          : await monitor.restartProcess(props.session.id, pid);
    if (ok) {
      ui.notify(
        "success",
        action === "stop" ? `已停止 PID ${pid}` : action === "reload" ? `已重载 PID ${pid}` : `已重启 PID ${pid}`,
      );
      controlAsk.value = null;
    }
  } finally {
    controlBusy.value = false;
  }
}

function requestKill(process: HostProcess, signal: "TERM" | "KILL"): void {
  killing.value = process;
  killSignal.value = signal;
}

async function confirmKill(): Promise<void> {
  const process = killing.value;
  if (process === null) {
    return;
  }
  killBusy.value = true;
  try {
    const ok = await monitor.killProcess(props.session.id, process.pid, killSignal.value);
    if (ok) {
      ui.notify(
        "success",
        killSignal.value === "KILL"
          ? `已向 PID ${process.pid} 发送 KILL`
          : `已向 PID ${process.pid} 发送 TERM`,
      );
      selected.value = new Set([...selected.value].filter((pid) => pid !== process.pid));
      killing.value = null;
    }
  } finally {
    killBusy.value = false;
  }
}

function filterProcesses(items: HostProcess[], needle: string): HostProcess[] {
  const q = needle.trim().toLowerCase();
  if (q === "") {
    return items;
  }
  return items.filter(
    (item) =>
      item.command.toLowerCase().includes(q) ||
      (item.name?.toLowerCase().includes(q) ?? false) ||
      (item.image?.toLowerCase().includes(q) ?? false) ||
      (item.program?.toLowerCase().includes(q) ?? false) ||
      item.user.toLowerCase().includes(q) ||
      item.label.toLowerCase().includes(q) ||
      item.kind.toLowerCase().includes(q) ||
      String(item.pid).includes(q),
  );
}

function sortProcesses(items: HostProcess[], key: ProcCol, dir: "asc" | "desc"): HostProcess[] {
  const sign = dir === "desc" ? -1 : 1;
  return [...items].sort((left, right) => sign * compareProcess(left, right, key));
}

function compareProcess(left: HostProcess, right: HostProcess, key: ProcCol): number {
  switch (key) {
    case "kind":
      return left.label.localeCompare(right.label);
    case "name": {
      // A blank is not "before a": unnamed rows sort after every named one.
      const l = rowName(left).primary || "\u{10FFFF}";
      const r = rowName(right).primary || "\u{10FFFF}";
      return l.localeCompare(r);
    }
    case "pid":
      return left.pid - right.pid;
    case "user":
      return left.user.localeCompare(right.user);
    case "state":
      return left.state.localeCompare(right.state);
    case "cpu":
      return left.cpuPercentMilli - right.cpuPercentMilli;
    case "mem":
      return left.rssBytes - right.rssBytes;
    case "start":
      return (left.etimeSecs ?? -1) - (right.etimeSecs ?? -1);
    default:
      return left.command.localeCompare(right.command);
  }
}

function filterConnections(
  items: HostConnection[],
  needle: string,
  pid: number | null = null,
): HostConnection[] {
  const scoped = pid === null ? items : items.filter((item) => item.pid === pid);
  const q = needle.trim().toLowerCase();
  if (q === "") {
    return scoped;
  }
  return scoped.filter(
    (item) =>
      item.localAddress.toLowerCase().includes(q) ||
      item.remoteAddress.toLowerCase().includes(q) ||
      (item.process ?? "").toLowerCase().includes(q) ||
      item.state.toLowerCase().includes(q) ||
      connectionState(item).toLowerCase().includes(q) ||
      (item.pid !== null && String(item.pid).includes(q)),
  );
}

const focusRoot = ref<HTMLElement | null>(null);
// Move focus in on open, keep Tab inside, and hand focus back on close, so
// keys stop reaching the terminal underneath.
useDialogFocus({ isOpen: () => props.open, root: focusRoot });
</script>

<template>
  <Teleport to="body">
    <Transition name="dialog">
      <div
        v-if="open"
        class="overlay"
        :class="{ 'is-resizing': frame.resizing || colResizing }"
        @click.self="requestClose"
      >
        <section
          ref="focusRoot"
          class="dialog card inspect"
          :class="{ 'inspect--resizing': frame.resizing, 'inspect--col-resizing': colResizing }"
          :style="frame.style"
          role="dialog"
          aria-modal="true"
          :aria-label="`「${session.hostName}」的进程与端口`"
        >
          <div class="inspect-body">
          <header class="chrome">
            <input
              v-model="query"
              class="input search"
              type="search"
              :placeholder="
                currentTab === 'processes'
                  ? '搜索 PID / 用户 / 命令 / 类型'
                  : socketPid !== null
                    ? '在这份列表里再搜地址或状态'
                    : '搜索地址、进程、状态'
              "
            />
            <label v-if="currentTab === 'processes'" class="auto">
              自动刷新
              <input v-model="autoRefresh" type="checkbox" />
            </label>
            <button
              type="button"
              class="button button--small"
              :disabled="monitor.inspectLoading"
              :aria-label="'刷新'"
              @click="reload(session.id)"
            >
              刷新
            </button>
            <button type="button" class="icon-close" aria-label="关闭" @click="requestClose">
              ×
            </button>
          </header>

          <div class="meta">
            <div class="tabs" role="tablist">
              <button
                type="button"
                role="tab"
                :aria-selected="currentTab === 'processes'"
                @click="switchTab('processes')"
              >
                进程
              </button>
              <button
                type="button"
                role="tab"
                :aria-selected="currentTab === 'connections'"
                @click="switchTab('connections')"
              >
                端口 / 连接
              </button>
            </div>
            <p v-if="asOfLabel" class="as-of muted">{{ asOfLabel }}</p>
          </div>

          <p v-if="monitor.inspectError" class="error">{{ daemonErrorMessage(monitor.inspectError) }}</p>

          <div
            v-if="currentTab === 'processes' && monitor.watches.length"
            class="watch-list"
            aria-label="已开启告警"
          >
            <p class="watch-list-title">已开启告警</p>
            <div v-for="watch in monitor.watches" :key="watch.id" class="watch-row">
              <span class="watch-label">{{ watch.label }}</span>
              <span class="muted mono">{{ watch.target.split("\n")[0] }}</span>
              <span v-if="channels.nameOf(watch.channelId)" class="watch-channel muted">
                → {{ channels.nameOf(watch.channelId) }}
              </span>
              <button
                type="button"
                class="act"
                :disabled="monitor.watchBusy"
                @click="void monitor.disableWatch(session.id, watch.id)"
              >
                关闭
              </button>
            </div>
          </div>

          <p v-if="currentTab === 'processes' && runtimeNotice" class="runtime-notice" role="status">
            容器的名称和镜像读不到：{{ runtimeNotice }}。在主机设置里填上登录用户的 sudo 密码，或给它配置免密 sudo，刷新后即可显示；把登录用户加进 docker 组也行，但要重连才生效。
          </p>

          <div class="workspace">
          <div class="table-wrap">
            <table
              v-if="currentTab === 'processes'"
              class="proc-table"
              :style="{ width: `${procTableWidth}px` }"
            >
              <colgroup>
                <col :style="{ width: `${procCols.widths.check}px` }" />
                <col
                  v-for="column in visibleColumns"
                  :key="column.id"
                  :style="{ width: `${procCols.widths[column.id]}px` }"
                />
                <col :style="{ width: `${procCols.widths.actions}px` }" />
              </colgroup>
              <thead>
                <tr>
                  <th class="check-col">
                    <input
                      type="checkbox"
                      :checked="allSelected"
                      :aria-label="'全选进程'"
                      @change="toggleAll"
                    />
                    <span
                      class="col-resizer"
                      role="separator"
                      aria-orientation="vertical"
                      aria-label="调整选择列宽"
                      :aria-valuenow="procCols.widths.check"
                      :aria-valuemin="PROC_WIDTH_MIN.check"
                      :aria-valuemax="INSPECT_COL_MAX_WIDTH"
                      tabindex="0"
                      @pointerdown.stop="onProcColDown('check', $event)"
                      @pointermove="onProcColMove"
                      @pointerup="onProcColUp"
                      @pointercancel="onProcColUp"
                      @click.stop
                      @dblclick.stop="procCols.reset('check')"
                      @keydown="onProcColKey('check', $event)"
                    />
                  </th>
                  <th
                    v-for="column in visibleColumns"
                    :key="column.id"
                    :class="{ 'is-sorted': sortKey === column.id, cmd: column.id === 'command' }"
                    @click="toggleSort(column.id)"
                  >
                    <span class="th-label">
                      {{ column.label }}
                      <span class="sort">{{ sortMark(column.id) }}</span>
                    </span>
                    <span
                      class="col-resizer"
                      role="separator"
                      aria-orientation="vertical"
                      :aria-label="`调整「${column.label}」列宽`"
                      :aria-valuenow="procCols.widths[column.id]"
                      :aria-valuemin="PROC_WIDTH_MIN[column.id]"
                      :aria-valuemax="INSPECT_COL_MAX_WIDTH"
                      tabindex="0"
                      @pointerdown.stop="onProcColDown(column.id, $event)"
                      @pointermove="onProcColMove"
                      @pointerup="onProcColUp"
                      @pointercancel="onProcColUp"
                      @click.stop
                      @dblclick.stop="procCols.reset(column.id)"
                      @keydown="onProcColKey(column.id, $event)"
                    />
                  </th>
                  <th class="actions-col">
                    <div class="actions-head">
                      <span>操作</span>
                      <MenuButton label="显示的列">
                        <label
                          v-for="column in COLUMNS"
                          :key="column.id"
                          class="menu-item column-item"
                          @click.stop
                        >
                          <input
                            type="checkbox"
                            :checked="columnOn(column.id)"
                            @change="toggleColumn(column.id)"
                          />
                          {{ column.label }}
                        </label>
                      </MenuButton>
                    </div>
                    <span
                      class="col-resizer"
                      role="separator"
                      aria-orientation="vertical"
                      aria-label="调整操作列宽"
                      :aria-valuenow="procCols.widths.actions"
                      :aria-valuemin="PROC_WIDTH_MIN.actions"
                      :aria-valuemax="INSPECT_COL_MAX_WIDTH"
                      tabindex="0"
                      @pointerdown.stop="onProcColDown('actions', $event)"
                      @pointermove="onProcColMove"
                      @pointerup="onProcColUp"
                      @pointercancel="onProcColUp"
                      @click.stop
                      @dblclick.stop="procCols.reset('actions')"
                      @keydown="onProcColKey('actions', $event)"
                    />
                  </th>
                </tr>
              </thead>
              <tbody>
                <tr v-if="filteredProcesses.length === 0">
                  <td :colspan="visibleColumns.length + 2" class="muted">没有匹配的进程</td>
                </tr>
                <tr
                  v-for="process in filteredProcesses"
                  :key="process.pid"
                  :class="{ 'is-selected': selected.has(process.pid) }"
                  @click="togglePid(process.pid)"
                >
                  <td class="check-col" @click.stop>
                    <input
                      type="checkbox"
                      :checked="selected.has(process.pid)"
                      :aria-label="`选择 PID ${process.pid}`"
                      @change="togglePid(process.pid)"
                    />
                  </td>
                  <td v-if="columnOn('kind')">
                    <span class="kind" :data-family="process.family">{{ process.label }}</span>
                  </td>
                  <td v-if="columnOn('name')" class="name" :title="rowNameTitle(process)">
                    <span class="name-primary">{{ rowName(process).primary }}</span>
                    <span v-if="rowName(process).secondary" class="name-secondary muted">
                      {{ rowName(process).secondary }}
                    </span>
                  </td>
                  <td v-if="columnOn('pid')" class="mono">{{ process.pid }}</td>
                  <td v-if="columnOn('user')">{{ process.user }}</td>
                  <td v-if="columnOn('state')">
                    <span class="stat">{{ stateBadge(process.state) }}</span>
                  </td>
                  <td v-if="columnOn('cpu')" class="mono">{{ formatPercentMilli(process.cpuPercentMilli) }}</td>
                  <td v-if="columnOn('mem')" class="mono">{{ formatProcessMem(process.rssBytes) }}</td>
                  <td v-if="columnOn('start')" class="mono">{{ formatProcessStart(process.etimeSecs) }}</td>
                  <td v-if="columnOn('command')" class="cmd" :title="process.command">{{ process.command }}</td>
                  <td class="actions-col" @click.stop>
                    <button type="button" class="act" @click="openDetails(process)">详情</button>
                    <button
                      v-if="process.containerId"
                      type="button"
                      class="act"
                      @click="openContainer(process.containerId)"
                    >
                      容器
                    </button>
                    <button type="button" class="act" @click="requestKill(process, 'TERM')">结束</button>
                    <button type="button" class="act act--kill" @click="requestKill(process, 'KILL')">
                      强制结束
                    </button>
                  </td>
                </tr>
              </tbody>
            </table>

            <div v-else class="socket-pane">
              <p v-if="socketPid !== null" class="focus-bar">
                只看 {{ socketFocusLabel }} 谁在听、谁连上来了
                <button type="button" class="act" @click="showAllSockets">显示这台机器全部连接</button>
              </p>
              <table class="proc-table" :style="{ width: `${connTableWidth}px` }">
                <colgroup>
                  <col
                    v-for="column in CONN_COLUMNS"
                    :key="column.id"
                    :style="{ width: `${connCols.widths[column.id]}px` }"
                  />
                </colgroup>
                <thead>
                  <tr>
                    <th v-for="column in CONN_COLUMNS" :key="column.id">
                      <span class="th-label">{{ column.label }}</span>
                      <span
                        class="col-resizer"
                        role="separator"
                        aria-orientation="vertical"
                        :aria-label="`调整「${column.label}」列宽`"
                        :aria-valuenow="connCols.widths[column.id]"
                        :aria-valuemin="CONN_WIDTH_MIN[column.id]"
                        :aria-valuemax="INSPECT_COL_MAX_WIDTH"
                        tabindex="0"
                        @pointerdown.stop="onConnColDown(column.id, $event)"
                        @pointermove="onConnColMove"
                        @pointerup="onConnColUp"
                        @pointercancel="onConnColUp"
                        @click.stop
                        @dblclick.stop="connCols.reset(column.id)"
                        @keydown="onConnColKey(column.id, $event)"
                      />
                    </th>
                  </tr>
                </thead>
                <tbody>
                  <tr v-if="filteredConnections.length === 0">
                    <td colspan="6" class="muted">
                      {{ socketPid !== null ? "这个进程当前没有套接字" : "没有匹配的连接" }}
                    </td>
                  </tr>
                  <tr
                    v-for="(item, index) in filteredConnections"
                    :key="`${item.protocol}-${item.localAddress}-${index}`"
                  >
                    <td class="mono">{{ item.protocol }}</td>
                    <td class="mono">{{ item.localAddress }}</td>
                    <td class="mono">{{ item.remoteAddress || "—" }}</td>
                    <td>
                      <span :class="item.listen ? 'stat' : undefined">{{ connectionState(item) }}</span>
                    </td>
                    <td class="mono">{{ item.pid ?? "-" }}</td>
                    <td>{{ item.process ?? "-" }}</td>
                  </tr>
                </tbody>
              </table>
            </div>
          </div>
          <ContainerDetailPane
            v-if="monitor.detailPane === 'container'"
            :session-id="session.id"
            :details="monitor.containerDetails"
            :loading="monitor.containerDetailsLoading"
            :error="monitor.containerDetailsError ? daemonErrorMessage(monitor.containerDetailsError) : null"
            @close="monitor.clearProcessDetails()"
            @back="monitor.showProcessPane()"
            @retry="monitor.retryContainerDetails(session.id)"
            @restart="requestContainerRestart"
            @stop="requestContainerStop"
            @open-process="openMember"
            @open-path="openRemotePath"
          />
          <ProcessDetailPane
            v-else-if="monitor.processDetails !== null || monitor.processDetailsLoading || monitor.processDetailsError"
            :session-id="session.id"
            :details="monitor.processDetails"
            :loading="monitor.processDetailsLoading"
            :error="monitor.processDetailsError ? daemonErrorMessage(monitor.processDetailsError) : null"
            :pid="monitor.processDetailsPid"
            :label="monitor.processDetailsLabel"
            :name="monitor.processDetailsName"
            :program="monitor.processDetailsProgram"
            :image="monitor.processDetailsImage"
            @close="monitor.clearProcessDetails()"
            @restart="requestRestart"
            @stop="requestStop"
            @reload="requestReload"
            @retry="monitor.retryProcessDetails(session.id)"
            @kill="requestPaneKill"
            @open-container="openContainer"
            @open-path="openRemotePath"
            @show-connections="showConnections"
          />
          </div>
          </div>
          <div
            v-for="edge in INSPECT_RESIZE_EDGES"
            :key="edge"
            class="win-resizer"
            :data-edge="edge"
            role="separator"
            :aria-orientation="edge === 'n' || edge === 's' ? 'horizontal' : 'vertical'"
            :aria-label="frameResizeLabel(edge)"
            :aria-valuenow="edge === 'se' ? frame.width : undefined"
            :aria-valuemin="edge === 'se' ? INSPECT_FRAME_MIN_WIDTH : undefined"
            :tabindex="edge === 'se' ? 0 : -1"
            @pointerdown.stop="onFrameDown(edge, $event)"
            @pointermove="onFrameMove"
            @pointerup="onFrameUp"
            @pointercancel="onFrameUp"
            @click.stop
            @dblclick.stop="edge === 'se' ? frame.reset() : undefined"
            @keydown="onFrameKey"
          />
        </section>
      </div>
    </Transition>

    <ConfirmDialog
      :open="killing !== null"
      :title="killSignal === 'KILL' ? '强制结束进程' : '结束进程'"
      :message="
        killSignal === 'KILL'
          ? `向 PID ${killing?.pid ?? ''}（${killing?.command ?? ''}）发送 SIGKILL？`
          : `向 PID ${killing?.pid ?? ''}（${killing?.command ?? ''}）发送 SIGTERM？`
      "
      :detail="killSignal === 'KILL' ? '进程会被立即杀掉，来不及收拾。' : '若进程忽略 TERM，再用强制结束发 KILL。'"
      :confirm-label="killSignal === 'KILL' ? '发送 KILL' : '发送 TERM'"
      danger
      :busy="killBusy"
      @confirm="confirmKill"
      @cancel="killing = null"
    />
    <ConfirmDialog
      :open="controlAsk !== null"
      :title="controlTitle"
      :message="controlMessage"
      :detail="controlHint"
      :confirm-label="controlLabel"
      danger
      :busy="controlBusy"
      @confirm="confirmControl"
      @cancel="controlAsk = null"
    />
  </Teleport>
</template>

<style scoped>
.overlay {
  position: fixed;
  inset: 0;
  z-index: 50;
  background: var(--overlay);
}

.overlay.is-resizing,
.inspect--resizing,
.inspect--col-resizing {
  user-select: none;
}

.inspect {
  position: absolute;
  display: flex;
  flex-direction: column;
  overflow: hidden;
}

.inspect-body {
  display: grid;
  flex: 1;
  grid-template-rows: auto auto auto minmax(0, 1fr);
  gap: var(--space-2);
  min-height: 0;
  padding: var(--space-3);
  overflow: hidden;
}

.chrome {
  display: flex;
  align-items: center;
  gap: var(--space-2);
}

.search {
  flex: 1;
}

.auto {
  display: flex;
  align-items: center;
  gap: var(--space-2);
  color: var(--text-muted);
  font-size: 12px;
  white-space: nowrap;
}

.icon-close {
  width: 32px;
  height: 32px;
  border: 0;
  border-radius: var(--radius-sm);
  background: transparent;
  color: var(--text-muted);
  font-size: 20px;
  line-height: 1;
  cursor: pointer;
}

.icon-close:hover {
  background: var(--surface-hover);
  color: var(--text-strong);
}

.meta {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--space-3);
}

.as-of {
  font-size: 11px;
  font-family: var(--font-mono);
}

.watch-list {
  display: grid;
  gap: 6px;
  margin: 0 0 var(--space-2);
  padding: 8px 10px;
  border-radius: var(--radius-sm);
  background: var(--surface-sunken);
}

.watch-list-title {
  margin: 0;
  color: var(--text-muted);
  font-size: 11px;
  font-weight: 700;
}

.watch-row {
  display: flex;
  flex-wrap: wrap;
  align-items: baseline;
  gap: 8px;
}

.watch-label {
  font-size: 12px;
  font-weight: 650;
}

.watch-channel {
  font-size: 11px;
}

.tabs {
  display: flex;
  gap: 2px;
}

.tabs button {
  border: 0;
  padding: 4px 10px;
  border-radius: var(--radius-sm);
  background: transparent;
  cursor: pointer;
  font-size: 12px;
  font-weight: 600;
}

.tabs button[aria-selected="true"] {
  background: var(--accent-soft);
  color: var(--accent);
}

.workspace {
  display: grid;
  grid-template-columns: minmax(0, 1fr) auto;
  min-height: 0;
}

.table-wrap {
  min-height: 0;
  overflow: auto;
  overscroll-behavior: contain;
  border-radius: var(--radius-sm);
  background: var(--surface-code);
}

.socket-pane {
  display: flex;
  flex-direction: column;
  min-height: 0;
}

.focus-bar {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  justify-content: space-between;
  gap: var(--space-2);
  margin: 0;
  padding: 8px 10px;
  border-bottom: 1px solid var(--line-soft);
  background: var(--state-info-soft);
  color: var(--state-info);
  font-size: 12px;
}

.focus-bar .act {
  color: inherit;
  font-weight: 700;
}

.proc-table {
  table-layout: fixed;
  border-collapse: collapse;
  font-size: 12px;
}

.proc-table th,
.proc-table td {
  padding: 7px 10px;
  border-bottom: 1px solid var(--line-soft);
  text-align: left;
  vertical-align: middle;
  white-space: nowrap;
}

.proc-table td {
  overflow: hidden;
  text-overflow: ellipsis;
}

.proc-table th {
  position: sticky;
  top: 0;
  /* Above sticky action cells so the column picker is not covered by 结束. */
  z-index: 3;
  overflow: visible;
  color: var(--text-muted);
  background: var(--surface-code);
  font-size: 11px;
  font-weight: 700;
  letter-spacing: 0.04em;
  cursor: pointer;
  user-select: none;
}

.th-label {
  display: block;
  overflow: hidden;
  text-overflow: ellipsis;
}

.socket-pane .proc-table th,
.proc-table th.check-col {
  cursor: default;
}

.proc-table th.is-sorted {
  color: var(--text-strong);
  background: var(--surface-active);
}

.sort {
  margin-left: 4px;
  font-size: 10px;
  opacity: 0.7;
}

.proc-table tbody tr:hover,
.proc-table tbody tr.is-selected {
  background: var(--surface-hover);
}

.check-col {
  width: 36px;
}

.cmd,
.name {
  overflow: hidden;
  text-overflow: ellipsis;
}

.name-primary {
  font-weight: 600;
}

.name-secondary {
  margin-left: 6px;
  font-size: 11px;
}

.runtime-notice {
  margin: 0 0 var(--space-2);
  padding: 6px 10px;
  border-radius: var(--radius-sm);
  background: var(--state-warn-soft);
  color: var(--state-warn);
  font-size: 12px;
  line-height: 1.5;
}

.kind {
  display: inline-flex;
  align-items: center;
  padding: 1px 6px;
  border-radius: var(--radius-sm);
  background: var(--surface-sunken);
  color: var(--text-muted);
  font-size: 11px;
  font-weight: 700;
}

.kind[data-family="runtime"] { background: var(--state-info-soft); color: var(--state-info); }
.kind[data-family="container"] { background: var(--state-done-soft); color: var(--state-done); }
.kind[data-family="engine"] { background: var(--state-done-soft); color: var(--state-done); }
.kind[data-family="web"] { background: var(--accent-soft); color: var(--accent); }
.kind[data-family="data"] { background: var(--state-running-soft); color: var(--state-running); }
.kind[data-family="queue"] { background: var(--state-warn-soft); color: var(--state-warn); }
.kind[data-family="app"] { background: var(--state-info-soft); color: var(--state-info); }
.kind[data-family="os"] { background: var(--surface-sunken); color: var(--text-muted); }

.stat {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  min-width: 22px;
  padding: 1px 6px;
  border-radius: var(--radius-sm);
  background: var(--state-info-soft);
  color: var(--state-info);
  font-size: 11px;
  font-weight: 700;
}

.actions-col {
  position: sticky;
  right: 0;
  z-index: 1;
  overflow: visible;
  background: var(--surface-code);
  text-align: right;
  white-space: nowrap;
}

.proc-table th.actions-col {
  z-index: 4;
  cursor: default;
}

.actions-head {
  display: flex;
  align-items: center;
  justify-content: flex-end;
  gap: 6px;
}

.act {
  border: 0;
  padding: 0 6px;
  background: transparent;
  color: var(--text-default);
  cursor: pointer;
  font-size: 12px;
}

.act:hover {
  text-decoration: underline;
}

.act--kill {
  color: var(--state-error);
  font-weight: 700;
}

.column-item {
  gap: var(--space-2);
}

.error {
  color: var(--state-error);
  font-size: 12px;
}

.col-resizer {
  position: absolute;
  top: 0;
  right: -3px;
  bottom: 0;
  z-index: 5;
  width: 7px;
  cursor: col-resize;
  touch-action: none;
}

.col-resizer::after {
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

.col-resizer:hover::after,
.col-resizer:focus-visible::after,
.inspect--col-resizing .col-resizer:focus::after {
  opacity: 1;
}

.win-resizer {
  position: absolute;
  z-index: 6;
  touch-action: none;
}

.win-resizer[data-edge="n"],
.win-resizer[data-edge="s"] {
  left: 10px;
  right: 10px;
  height: 6px;
  cursor: ns-resize;
}

.win-resizer[data-edge="n"] {
  top: -3px;
}

.win-resizer[data-edge="s"] {
  bottom: -3px;
}

.win-resizer[data-edge="e"],
.win-resizer[data-edge="w"] {
  top: 10px;
  bottom: 10px;
  width: 6px;
  cursor: ew-resize;
}

.win-resizer[data-edge="e"] {
  right: -3px;
}

.win-resizer[data-edge="w"] {
  left: -3px;
}

.win-resizer[data-edge="ne"],
.win-resizer[data-edge="nw"],
.win-resizer[data-edge="se"],
.win-resizer[data-edge="sw"] {
  width: 14px;
  height: 14px;
}

.win-resizer[data-edge="ne"] {
  top: -3px;
  right: -3px;
  cursor: nesw-resize;
}

.win-resizer[data-edge="nw"] {
  top: -3px;
  left: -3px;
  cursor: nwse-resize;
}

.win-resizer[data-edge="se"] {
  right: -3px;
  bottom: -3px;
  cursor: nwse-resize;
}

.win-resizer[data-edge="sw"] {
  bottom: -3px;
  left: -3px;
  cursor: nesw-resize;
}

.win-resizer[data-edge="se"]::after {
  content: "";
  position: absolute;
  right: 4px;
  bottom: 4px;
  width: 8px;
  height: 8px;
  border-right: 2px solid var(--text-muted);
  border-bottom: 2px solid var(--text-muted);
  opacity: 0.55;
}
</style>
