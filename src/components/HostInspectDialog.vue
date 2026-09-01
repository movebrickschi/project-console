<script setup lang="ts">
import { computed, onBeforeUnmount, ref, watch } from "vue";

import type { HostConnection, HostProcess, SshSessionInfo } from "../api/generated";
import { useHostMonitorStore } from "../stores/hostMonitor";
import { useUiStore } from "../stores/ui";
import {
  formatAsOf,
  formatPercentMilli,
  formatProcessMem,
  formatProcessStart,
} from "../utils/hostMonitor";
import ConfirmDialog from "./ConfirmDialog.vue";
import MenuButton from "./MenuButton.vue";

const props = defineProps<{
  open: boolean;
  session: SshSessionInfo;
  tab: "processes" | "connections";
}>();
const emit = defineEmits<{ close: [] }>();

type ProcCol = "pid" | "user" | "state" | "cpu" | "mem" | "start" | "command";

const COLUMNS: { id: ProcCol; label: string }[] = [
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
const ui = useUiStore();
const query = ref("");
const currentTab = ref(props.tab);
const killing = ref<HostProcess | null>(null);
const killSignal = ref<"TERM" | "KILL">("TERM");
const killBusy = ref(false);
const autoRefresh = ref(true);
const selected = ref<Set<number>>(new Set());
const sortKey = ref<ProcCol>("cpu");
const sortDir = ref<"asc" | "desc">("desc");
const hidden = ref<Set<ProcCol>>(readHidden());
let refreshTimer: number | null = null;

const visibleColumns = computed(() => COLUMNS.filter((column) => !hidden.value.has(column.id)));
const asOfLabel = computed(() => formatAsOf(monitor.inspectAsOf));
const filteredProcesses = computed(() =>
  sortProcesses(filterProcesses(monitor.processes, query.value), sortKey.value, sortDir.value),
);
const filteredConnections = computed(() => filterConnections(monitor.connections, query.value));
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
      return;
    }
    currentTab.value = tab;
    query.value = "";
    selected.value = new Set();
    void reload(sessionId, tab);
    syncAutoRefresh();
  },
  { immediate: true },
);

watch([autoRefresh, currentTab], () => {
  if (props.open) {
    syncAutoRefresh();
  }
});

onBeforeUnmount(stopAutoRefresh);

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
      item.user.toLowerCase().includes(q) ||
      String(item.pid).includes(q),
  );
}

function sortProcesses(items: HostProcess[], key: ProcCol, dir: "asc" | "desc"): HostProcess[] {
  const sign = dir === "desc" ? -1 : 1;
  return [...items].sort((left, right) => sign * compareProcess(left, right, key));
}

function compareProcess(left: HostProcess, right: HostProcess, key: ProcCol): number {
  switch (key) {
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

function filterConnections(items: HostConnection[], needle: string): HostConnection[] {
  const q = needle.trim().toLowerCase();
  if (q === "") {
    return items;
  }
  return items.filter(
    (item) =>
      item.localAddress.toLowerCase().includes(q) ||
      item.remoteAddress.toLowerCase().includes(q) ||
      (item.process ?? "").toLowerCase().includes(q) ||
      item.state.toLowerCase().includes(q),
  );
}
</script>

<template>
  <Teleport to="body">
    <Transition name="dialog">
      <div v-if="open" class="overlay" @click.self="emit('close')">
        <section
          class="dialog card inspect"
          role="dialog"
          aria-modal="true"
          :aria-label="`「${session.hostName}」的进程与端口`"
        >
          <header class="chrome">
            <input
              v-model="query"
              class="input search"
              type="search"
              :placeholder="currentTab === 'processes' ? '搜索 PID / 用户 / 命令' : '搜索地址、进程、状态'"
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
            <button type="button" class="icon-close" aria-label="关闭" @click="emit('close')">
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

          <p v-if="monitor.inspectError" class="error">{{ monitor.inspectError.message }}</p>

          <div class="table-wrap scroll-y">
            <table v-if="currentTab === 'processes'" class="proc-table">
              <thead>
                <tr>
                  <th class="check-col">
                    <input
                      type="checkbox"
                      :checked="allSelected"
                      :aria-label="'全选进程'"
                      @change="toggleAll"
                    />
                  </th>
                  <th
                    v-for="column in visibleColumns"
                    :key="column.id"
                    :class="{ 'is-sorted': sortKey === column.id, cmd: column.id === 'command' }"
                    @click="toggleSort(column.id)"
                  >
                    {{ column.label }}
                    <span class="sort">{{ sortMark(column.id) }}</span>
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
                    <button type="button" class="act" @click="requestKill(process, 'TERM')">结束</button>
                    <button type="button" class="act act--kill" @click="requestKill(process, 'KILL')">
                      强制结束
                    </button>
                  </td>
                </tr>
              </tbody>
            </table>

            <table v-else class="proc-table">
              <thead>
                <tr>
                  <th>协议</th>
                  <th>本端</th>
                  <th>对端</th>
                  <th>状态</th>
                  <th>PID</th>
                  <th>进程</th>
                </tr>
              </thead>
              <tbody>
                <tr v-if="filteredConnections.length === 0">
                  <td colspan="6" class="muted">没有匹配的连接</td>
                </tr>
                <tr
                  v-for="(item, index) in filteredConnections"
                  :key="`${item.protocol}-${item.localAddress}-${index}`"
                >
                  <td class="mono">{{ item.protocol }}</td>
                  <td class="mono">{{ item.localAddress }}</td>
                  <td class="mono">{{ item.remoteAddress }}</td>
                  <td>
                    <span v-if="item.listen" class="stat">LISTEN</span>
                    <span v-else>{{ item.state }}</span>
                  </td>
                  <td class="mono">{{ item.pid ?? "-" }}</td>
                  <td>{{ item.process ?? "-" }}</td>
                </tr>
              </tbody>
            </table>
          </div>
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
  </Teleport>
</template>

<style scoped>
.overlay {
  position: fixed;
  inset: 0;
  z-index: 50;
  display: grid;
  place-items: center;
  padding: var(--space-3);
  background: var(--overlay);
}

.inspect {
  width: min(1180px, calc(100vw - 24px));
  height: min(720px, calc(100vh - 24px));
  display: grid;
  grid-template-rows: auto auto auto minmax(0, 1fr);
  gap: var(--space-2);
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

.table-wrap {
  min-height: 0;
  border-radius: var(--radius-sm);
  background: var(--surface-code);
}

.proc-table {
  width: 100%;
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

.proc-table th {
  position: sticky;
  top: 0;
  z-index: 1;
  color: var(--text-muted);
  background: var(--surface-code);
  font-size: 11px;
  font-weight: 700;
  letter-spacing: 0.04em;
  cursor: pointer;
  user-select: none;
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

.cmd {
  max-width: 420px;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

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
  z-index: 2;
  background: var(--surface-code);
  text-align: right;
  white-space: nowrap;
}

.proc-table th.actions-col {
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
</style>
