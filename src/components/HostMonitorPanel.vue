<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch } from "vue";

import type { SshSessionInfo } from "../api/generated";
import { useHostMonitorStore } from "../stores/hostMonitor";
import { writeClipboard } from "../utils/clipboard";
import {
  coreCellTone,
  defaultNicNames,
  formatCompactBytes,
  formatCompactRate,
  formatPercentMilli,
  formatTimezone,
  formatUptimeSecs,
  sparklinePath,
  usageRatio,
} from "../utils/hostMonitor";
import HostInspectDialog from "./HostInspectDialog.vue";

defineOptions({ name: "HostMonitorPanel" });

const COLLAPSED_KEY = "pc.monitor.collapsed";
const CPU_CELLS = 40;
const CHART_WIDTH = 260;
const CPU_HEIGHT = 28;
const NET_HEIGHT = 44;
const COPY_RESET_MS = 1_200;

const props = defineProps<{ session: SshSessionInfo; active: boolean }>();

const monitor = useHostMonitorStore();
const collapsed = ref(window.localStorage.getItem(COLLAPSED_KEY) === "1");
const selectedDisk = ref<string | null>(null);
const inspectOpen = ref(false);
const inspectTab = ref<"processes" | "connections">("processes");
const copied = ref(false);
let copyTimer: number | null = null;

const snapshot = computed(() => monitor.snapshotOf(props.session.id));
const series = computed(() => monitor.seriesOf(props.session.id));
const chartId = computed(() => props.session.id.replace(/[^a-zA-Z0-9_-]/g, ""));

const osName = computed(() => snapshot.value?.os || "采集中…");
const coreCount = computed(() => snapshot.value?.cpuCores ?? snapshot.value?.cpuCoreUsage.length ?? 0);
const timezoneLine = computed(() => formatTimezone(snapshot.value?.timezone ?? null));

const nicNames = computed(() => snapshot.value?.nics.map((nic) => nic.name) ?? []);
const activeNics = computed(() =>
  monitor.nicsOf(props.session.hostId, nicNames.value, defaultNicNames(nicNames.value)),
);
const nicStats = computed(() => {
  const current = snapshot.value;
  if (current === null) {
    return [];
  }
  return current.nics.filter((nic) => activeNics.value.includes(nic.name));
});
const nicRx = computed(() => nicStats.value.reduce((sum, nic) => sum + nic.rxBps, 0));
const nicTx = computed(() => nicStats.value.reduce((sum, nic) => sum + nic.txBps, 0));
const nicRxTotal = computed(() => nicStats.value.reduce((sum, nic) => sum + nic.rxBytes, 0));
const nicTxTotal = computed(() => nicStats.value.reduce((sum, nic) => sum + nic.txBytes, 0));

const disks = computed(() => snapshot.value?.disks ?? []);
const disk = computed(() => {
  const items = disks.value;
  if (items.length === 0) {
    return null;
  }
  return items.find((item) => item.path === selectedDisk.value) ?? items[0] ?? null;
});
const diskRatio = computed(() =>
  usageRatio(disk.value?.usedBytes ?? null, disk.value?.totalBytes ?? null),
);

const cpuRatio = computed(() => Math.min(1, (snapshot.value?.cpuPercentMilli ?? 0) / 100_000));
const cpuChart = computed(() => sparklinePath(series.value.cpu, CHART_WIDTH, CPU_HEIGHT));
const nicRxChart = computed(() => sparklinePath(sumNicSeries("rx"), CHART_WIDTH, NET_HEIGHT));
const nicTxChart = computed(() => sparklinePath(sumNicSeries("tx"), CHART_WIDTH, NET_HEIGHT));
const hasCpuChart = computed(() => series.value.cpu.length >= 2);
const hasNetChart = computed(() => sumNicSeries("rx").length >= 2);

const memTotal = computed(() => snapshot.value?.memTotalBytes ?? 0);
const memFree = computed(() => snapshot.value?.memFreeBytes ?? 0);
const memCache = computed(() => snapshot.value?.memCachedBytes ?? 0);
const memUsed = computed(() => {
  const total = memTotal.value;
  if (total > 0 && (memFree.value > 0 || memCache.value > 0)) {
    return Math.max(0, total - memFree.value - memCache.value);
  }
  return snapshot.value?.memUsedBytes ?? 0;
});
const memParts = computed(() => {
  const total = Math.max(memTotal.value, 1);
  const used = (memUsed.value / total) * 100;
  const cache = (memCache.value / total) * 100;
  const free = Math.max(0, 100 - used - cache);
  return { used, cache, free };
});
const donutStyle = computed(() => {
  const { used, cache } = memParts.value;
  const cacheEnd = used + cache;
  return {
    background: `conic-gradient(
      var(--state-error) 0 ${used}%,
      var(--state-idle) ${used}% ${cacheEnd}%,
      var(--state-running) ${cacheEnd}% 100%
    )`,
  };
});

const coreRows = computed(() => {
  const usage = snapshot.value?.cpuCoreUsage ?? [];
  if (usage.length > 0) {
    return usage.map((core) => {
      const percent = core.percentMilli / 1_000;
      return {
        index: core.index,
        percent,
        cells: padCells(series.value.cores[core.index] ?? [percent]),
      };
    });
  }
  const count = coreCount.value;
  const overall = (snapshot.value?.cpuPercentMilli ?? 0) / 1_000;
  return Array.from({ length: count }, (_, index) => ({
    index,
    percent: overall,
    cells: padCells(series.value.cpu),
  }));
});

const topProcesses = computed(() => (snapshot.value?.topProcesses ?? []).slice(0, 8));

function padCells(values: number[]): Array<number | undefined> {
  const recent = values.slice(-CPU_CELLS);
  const pad = Math.max(0, CPU_CELLS - recent.length);
  return [...recent, ...Array.from({ length: pad }, () => undefined)];
}

function sumNicSeries(side: "rx" | "tx"): number[] {
  const names = activeNics.value;
  const rows = names
    .map((name) => series.value.nics[name]?.[side] ?? [])
    .filter((row) => row.length > 0);
  if (rows.length === 0) {
    return [];
  }
  const length = Math.max(...rows.map((row) => row.length));
  return Array.from({ length }, (_, index) =>
    rows.reduce((sum, row) => {
      const offset = length - row.length;
      return sum + (index < offset ? 0 : (row[index - offset] ?? 0));
    }, 0),
  );
}

function toggleCollapsed(): void {
  collapsed.value = !collapsed.value;
  window.localStorage.setItem(COLLAPSED_KEY, collapsed.value ? "1" : "0");
}

async function copyIp(): Promise<void> {
  await writeClipboard(snapshot.value?.ips[0] ?? props.session.address);
  copied.value = true;
  if (copyTimer !== null) {
    window.clearTimeout(copyTimer);
  }
  copyTimer = window.setTimeout(() => {
    copied.value = false;
    copyTimer = null;
  }, COPY_RESET_MS);
}

function selectNic(name: string): void {
  monitor.setNics(props.session.hostId, [name]);
}

function openInspect(tab: "processes" | "connections"): void {
  inspectTab.value = tab;
  inspectOpen.value = true;
}

onMounted(() => {
  void monitor.refresh(props.session.id);
});

onBeforeUnmount(() => {
  if (copyTimer !== null) {
    window.clearTimeout(copyTimer);
  }
});

watch(
  () => props.session.id,
  (sessionId) => {
    void monitor.refresh(sessionId);
  },
);

watch(disks, (items) => {
  if (selectedDisk.value === null && items[0] !== undefined) {
    selectedDisk.value = items[0].path;
  }
});
</script>

<template>
  <aside class="monitor" :class="{ 'monitor--collapsed': collapsed }" aria-label="主机监控">
    <header class="toolbar">
      <button
        type="button"
        class="collapse"
        :title="collapsed ? '展开监控' : '收起监控'"
        :aria-expanded="!collapsed"
        @click="toggleCollapsed"
      >
        <svg viewBox="0 0 16 16" width="14" height="14" aria-hidden="true">
          <path
            d="M6 3 11 8l-5 5"
            fill="none"
            stroke="currentColor"
            stroke-width="1.6"
            stroke-linecap="round"
            stroke-linejoin="round"
          />
        </svg>
        <span class="collapse-label">监控</span>
      </button>
    </header>

    <div v-if="!collapsed" class="body">
      <section class="hero">
        <div class="hero-row">
          <button
            type="button"
            class="os"
            :title="copied ? '已复制 IP' : snapshot?.ips[0] ?? session.address"
            @click="copyIp"
          >
            {{ osName }}
          </button>
          <div class="core-meter" :title="`${coreCount} 核`">
            <span class="core-label">{{ coreCount }} (Core)</span>
            <div
              class="core-bar"
              role="meter"
              :aria-valuenow="Math.round(cpuRatio * 100)"
              aria-valuemin="0"
              aria-valuemax="100"
            >
              <div class="core-fill" :style="{ width: `${cpuRatio * 100}%` }"></div>
            </div>
          </div>
        </div>
        <div class="hero-meta">
          <span>{{ timezoneLine }}</span>
          <span>运行时间 {{ formatUptimeSecs(snapshot?.uptimeSecs ?? null) }}</span>
        </div>
      </section>

      <section class="card cpu-card" aria-label="CPU">
        <div class="card-head">
          <span class="card-title">
            <span class="mark mark--cpu"></span>
            CPU
          </span>
          <span class="mono muted">{{ formatPercentMilli(snapshot?.cpuPercentMilli ?? null) }}</span>
        </div>
        <div class="spark spark--cpu">
          <svg
            v-if="hasCpuChart"
            class="chart cpu-spark"
            :viewBox="`0 0 ${CHART_WIDTH} ${CPU_HEIGHT}`"
            preserveAspectRatio="none"
            aria-hidden="true"
          >
            <defs>
              <linearGradient :id="`fill-${chartId}-cpu`" x1="0" y1="0" x2="0" y2="1">
                <stop offset="0%" stop-color="currentColor" stop-opacity="0.28" />
                <stop offset="100%" stop-color="currentColor" stop-opacity="0" />
              </linearGradient>
            </defs>
            <polygon :points="cpuChart.area" :fill="`url(#fill-${chartId}-cpu)`" />
            <polyline
              fill="none"
              stroke="currentColor"
              stroke-width="1.5"
              stroke-linejoin="round"
              stroke-linecap="round"
              :points="cpuChart.line"
            />
          </svg>
          <p v-else class="chart-empty">采集曲线中…</p>
        </div>
        <ul class="cores">
          <li v-for="core in coreRows" :key="core.index">
            <span class="core-index mono">{{ core.index }}</span>
            <div class="core-cells" :aria-label="`CPU ${core.index} ${core.percent.toFixed(1)}%`">
              <span
                v-for="(cell, cellIndex) in core.cells"
                :key="cellIndex"
                class="cell"
                :data-tone="coreCellTone(cell)"
              ></span>
            </div>
            <span class="core-pct mono">{{ core.percent.toFixed(1) }}%</span>
          </li>
          <li v-if="coreRows.length === 0" class="muted empty-core">等待 CPU 样本…</li>
        </ul>
      </section>

      <section class="card mem-card" aria-label="内存">
        <div class="card-head">
          <span class="card-title">
            <span class="mark mark--mem"></span>
            内存
          </span>
          <span class="mono muted">{{ formatCompactBytes(memTotal) }}</span>
        </div>
        <div class="mem-body">
          <div class="donut" :style="donutStyle" aria-hidden="true">
            <div class="donut-hole"></div>
          </div>
          <ul class="mem-legend">
            <li>
              <span class="swatch swatch--used"></span>
              <span>已用</span>
              <strong class="mono">{{ formatCompactBytes(memUsed) }}</strong>
            </li>
            <li>
              <span class="swatch swatch--cache"></span>
              <span>缓存</span>
              <strong class="mono">{{ formatCompactBytes(memCache) }}</strong>
            </li>
            <li>
              <span class="swatch swatch--free"></span>
              <span>空闲</span>
              <strong class="mono">{{ formatCompactBytes(memFree) }}</strong>
            </li>
          </ul>
        </div>
      </section>

      <section class="card net-card" aria-label="网络">
        <div class="card-head">
          <span class="card-title">
            <span class="mark mark--net"></span>
            网络
          </span>
          <div v-if="nicNames.length > 1" class="nics">
            <button
              v-for="name in nicNames"
              :key="name"
              type="button"
              class="chip"
              :class="{ 'chip--on': activeNics.includes(name) }"
              :aria-pressed="activeNics.includes(name)"
              :title="`查看 ${name}`"
              @click="selectNic(name)"
            >
              {{ name }}
            </button>
          </div>
        </div>
        <div class="spark spark--net">
          <svg
            v-if="hasNetChart"
            class="chart net-chart"
            :viewBox="`0 0 ${CHART_WIDTH} ${NET_HEIGHT}`"
            preserveAspectRatio="none"
            aria-hidden="true"
          >
            <polyline
              class="net-line net-line--tx"
              fill="none"
              stroke-width="1.5"
              stroke-linejoin="round"
              :points="nicTxChart.line"
            />
            <polyline
              class="net-line net-line--rx"
              fill="none"
              stroke-width="1.5"
              stroke-linejoin="round"
              :points="nicRxChart.line"
            />
          </svg>
          <p v-else class="chart-empty">等待样本…</p>
        </div>
        <div class="net-rows">
          <div class="net-row">
            <span class="net-dot net-dot--tx"></span>
            <span>上传</span>
            <strong class="mono">{{ formatCompactRate(nicTx) }}</strong>
            <span class="muted mono">{{ formatCompactBytes(nicTxTotal) }}</span>
          </div>
          <div class="net-track">
            <div class="net-fill net-fill--tx" :style="{ width: `${Math.min(100, (nicTx / Math.max(nicTx + nicRx, 1)) * 100)}%` }"></div>
          </div>
          <div class="net-row">
            <span class="net-dot net-dot--rx"></span>
            <span>下载</span>
            <strong class="mono">{{ formatCompactRate(nicRx) }}</strong>
            <span class="muted mono">{{ formatCompactBytes(nicRxTotal) }}</span>
          </div>
          <div class="net-track">
            <div class="net-fill net-fill--rx" :style="{ width: `${Math.min(100, (nicRx / Math.max(nicTx + nicRx, 1)) * 100)}%` }"></div>
          </div>
        </div>
      </section>

      <section class="card disk-card" aria-label="磁盘">
        <div class="card-head">
          <span class="card-title">
            <span class="mark mark--disk"></span>
            磁盘
          </span>
          <span class="mono muted">
            {{ formatCompactBytes(disk?.usedBytes ?? 0) }} / {{ formatCompactBytes(disk?.totalBytes ?? 0) }}
          </span>
        </div>
        <div class="disk-body">
          <div
            class="disk-stack"
            role="meter"
            :aria-valuenow="Math.round(diskRatio * 100)"
            aria-valuemin="0"
            aria-valuemax="100"
          >
            <div class="disk-used" :style="{ height: `${diskRatio * 100}%` }"></div>
          </div>
          <div class="disk-stats">
            <div>
              <span class="muted">读/s</span>
              <strong class="mono">{{ formatCompactRate(disk?.readBps ?? 0) }}</strong>
            </div>
            <div>
              <span class="muted">写/s</span>
              <strong class="mono">{{ formatCompactRate(disk?.writeBps ?? 0) }}</strong>
            </div>
            <p v-if="disk?.fstype" class="fstype muted">类型 {{ disk.fstype }}</p>
          </div>
        </div>
        <table v-if="disks.length > 0" class="mounts">
          <thead>
            <tr>
              <th>挂载</th>
              <th>大小</th>
              <th>可用</th>
              <th>已用%</th>
            </tr>
          </thead>
          <tbody>
            <tr
              v-for="item in disks"
              :key="item.path"
              :class="{ 'mount--on': item.path === disk?.path }"
              tabindex="0"
              :aria-selected="item.path === disk?.path"
              @click="selectedDisk = item.path"
              @keydown.enter.prevent="selectedDisk = item.path"
              @keydown.space.prevent="selectedDisk = item.path"
            >
              <td>{{ item.path }}</td>
              <td class="mono">{{ formatCompactBytes(item.totalBytes) }}</td>
              <td class="mono">{{ formatCompactBytes(item.availableBytes) }}</td>
              <td>
                <span class="used-pill">{{ Math.round(usageRatio(item.usedBytes, item.totalBytes) * 100) }}%</span>
              </td>
            </tr>
          </tbody>
        </table>
      </section>

      <section class="card proc-card" aria-label="进程">
        <div class="card-head">
          <span class="card-title">
            <span class="mark mark--proc"></span>
            进程管理
          </span>
          <div class="proc-actions">
            <button type="button" class="linkish" @click="openInspect('connections')">端口</button>
            <button type="button" class="linkish" @click="openInspect('processes')">查看全部</button>
          </div>
        </div>
        <table class="procs">
          <thead>
            <tr>
              <th>CPU</th>
              <th>MEM</th>
              <th>CMD</th>
            </tr>
          </thead>
          <tbody>
            <tr v-for="process in topProcesses" :key="process.pid">
              <td class="mono">{{ (process.cpuPercentMilli / 1_000).toFixed(1) }}%</td>
              <td class="mono">{{ (process.memPercentMilli / 1_000).toFixed(1) }}%</td>
              <td>
                <span class="cmd" :title="process.command">{{ process.command }}</span>
                <span class="pid muted">PID {{ process.pid }}</span>
              </td>
            </tr>
            <tr v-if="topProcesses.length === 0">
              <td colspan="3" class="muted empty-proc">暂无进程样本</td>
            </tr>
          </tbody>
        </table>
      </section>

      <p v-if="snapshot?.error" class="error">{{ snapshot.error }}</p>
    </div>

    <HostInspectDialog
      :open="inspectOpen"
      :session="session"
      :tab="inspectTab"
      @close="inspectOpen = false"
    />
  </aside>
</template>

<style scoped>
.monitor {
  display: grid;
  grid-template-rows: auto minmax(0, 1fr);
  width: 332px;
  min-width: 332px;
  min-height: 0;
  align-self: stretch;
  background: var(--surface-sunken);
  transition:
    width var(--duration-2) var(--ease-out),
    min-width var(--duration-2) var(--ease-out),
    background var(--duration-2) var(--ease-out);
}

.monitor--collapsed {
  width: 32px;
  min-width: 32px;
  background: var(--surface-code);
}

.toolbar {
  display: flex;
  align-items: center;
  justify-content: flex-end;
  padding: 6px 8px 4px;
}

.monitor--collapsed .toolbar {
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

.monitor--collapsed .collapse {
  flex-direction: column;
  gap: 6px;
  width: 100%;
  min-height: 0;
  padding: 10px 0 12px;
  border-radius: var(--radius-md) 0 0 var(--radius-md);
  background: var(--surface-raised);
  box-shadow: var(--shadow-sm);
}

.monitor--collapsed .collapse:hover {
  background: var(--accent-soft);
  color: var(--accent);
  box-shadow: none;
}

.monitor--collapsed .collapse svg {
  transform: rotate(180deg);
}

.collapse-label {
  letter-spacing: 0.04em;
}

.monitor--collapsed .collapse-label {
  writing-mode: vertical-rl;
  letter-spacing: 0.18em;
  font-size: 11px;
}

.body {
  display: flex;
  flex-direction: column;
  gap: 8px;
  min-height: 0;
  padding: 0 8px 10px;
  overflow: auto;
}

.hero,
.card {
  min-width: 0;
  padding: 10px;
  border-radius: var(--radius-md);
  background: var(--surface-raised);
  box-shadow: var(--shadow-sm);
}

.hero-row,
.card-head,
.hero-meta,
.mem-legend li,
.net-row {
  display: flex;
  align-items: center;
  gap: 8px;
}

.hero-row,
.card-head {
  justify-content: space-between;
}

.os {
  min-width: 0;
  overflow: hidden;
  border: 0;
  padding: 0;
  background: transparent;
  color: inherit;
  font-size: 13px;
  font-weight: 700;
  text-align: left;
  text-overflow: ellipsis;
  white-space: nowrap;
  cursor: pointer;
}

.core-meter {
  display: grid;
  gap: 3px;
  min-width: 108px;
}

.core-label,
.hero-meta,
.muted,
.card-title,
.mounts th,
.procs th {
  color: var(--text-muted);
  font-size: 11px;
  font-weight: 600;
}

.core-bar,
.net-track {
  height: 6px;
  overflow: hidden;
  border-radius: var(--radius-pill);
  background: var(--surface-sunken);
}

.core-fill {
  height: 100%;
  background: var(--state-running);
}

.hero-meta {
  justify-content: space-between;
  margin-top: 8px;
  font-size: 11px;
}

.proc-actions {
  display: flex;
  gap: 10px;
}

.card-title {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  color: var(--text-strong);
  font-size: 12px;
}

.mark {
  width: 12px;
  height: 12px;
  border-radius: 3px;
  background: var(--surface-control);
}

.mark--cpu {
  background: var(--state-running);
}

.mark--mem {
  background: var(--state-error);
}

.mark--net {
  background: var(--state-info);
}

.mark--disk {
  background: var(--state-warn);
}

.mark--proc {
  background: var(--state-done);
}

.spark {
  display: grid;
  height: 28px;
  margin: 8px 0;
  overflow: hidden;
  border-radius: 6px;
  background: var(--surface-sunken);
  color: var(--state-running);
}

.spark--net {
  height: 44px;
  color: var(--state-info);
}

.chart {
  display: block;
  width: 100%;
  height: 100%;
}

.chart-empty,
.empty-core,
.empty-proc {
  display: grid;
  place-items: center;
  margin: 0;
  color: var(--text-muted);
  font-size: 11px;
}

.cores,
.mem-legend,
.procs,
.mounts {
  margin: 0;
  padding: 0;
}

.cores {
  display: flex;
  flex-direction: column;
  gap: 4px;
  list-style: none;
}

.cores li {
  display: grid;
  grid-template-columns: 16px minmax(0, 1fr) 42px;
  gap: 6px;
  align-items: center;
}

.core-index,
.core-pct {
  font-size: 11px;
  color: var(--text-muted);
}

.core-pct {
  text-align: right;
}

.core-cells {
  display: grid;
  grid-template-columns: repeat(40, minmax(0, 1fr));
  gap: 1px;
  height: 10px;
}

.cell {
  min-width: 0;
  height: 100%;
  border-radius: 1px;
  background: var(--surface-sunken);
}

.cell[data-tone="idle"] {
  background: var(--state-running);
}

.cell[data-tone="mid"] {
  background: var(--state-warn);
}

.cell[data-tone="busy"] {
  background: var(--state-error);
}

.mem-body {
  display: grid;
  grid-template-columns: 64px minmax(0, 1fr);
  gap: 12px;
  align-items: center;
  margin-top: 8px;
}

.donut {
  width: 64px;
  height: 64px;
  border-radius: 50%;
}

.donut-hole {
  width: 38px;
  height: 38px;
  margin: 13px;
  border-radius: 50%;
  background: var(--surface-raised);
}

.mem-legend {
  display: grid;
  gap: 6px;
  list-style: none;
}

.mem-legend li {
  justify-content: space-between;
  font-size: 12px;
}

.mem-legend strong {
  margin-left: auto;
}

.swatch,
.net-dot {
  flex: none;
  width: 8px;
  height: 8px;
  border-radius: 50%;
}

.swatch--used,
.net-dot--tx {
  background: var(--state-error);
}

.swatch--cache {
  background: var(--state-idle);
}

.swatch--free,
.net-dot--rx {
  background: var(--state-running);
}

.nics {
  display: flex;
  flex-wrap: wrap;
  gap: 4px;
  justify-content: flex-end;
}

.chip {
  min-height: 20px;
  padding: 0 6px;
  border: 0;
  border-radius: var(--radius-pill);
  background: var(--surface-sunken);
  color: var(--text-muted);
  cursor: pointer;
  font-size: 10px;
}

.chip--on {
  background: var(--surface-control);
  color: var(--text-strong);
}

.net-line--tx {
  stroke: var(--state-error);
}

.net-line--rx {
  stroke: var(--state-running);
}

.net-rows {
  display: grid;
  gap: 4px;
}

.net-row strong {
  margin-left: auto;
}

.net-fill {
  height: 100%;
}

.net-fill--tx {
  background: var(--state-error);
}

.net-fill--rx {
  background: var(--state-info);
}

.disk-body {
  display: grid;
  grid-template-columns: 18px minmax(0, 1fr);
  gap: 10px;
  align-items: center;
  margin: 8px 0;
}

.disk-stack {
  display: flex;
  flex-direction: column;
  justify-content: flex-end;
  height: 52px;
  overflow: hidden;
  border-radius: 4px;
  background: var(--state-running-soft);
}

.disk-used {
  width: 100%;
  background: var(--state-warn);
}

.disk-stats {
  display: grid;
  grid-template-columns: 1fr 1fr;
  gap: 6px 12px;
  font-size: 12px;
}

.disk-stats strong {
  display: block;
}

.fstype {
  grid-column: 1 / -1;
  margin: 0;
  text-align: right;
}

.mounts,
.procs {
  width: 100%;
  border-collapse: collapse;
  font-size: 11px;
}

.mounts th,
.mounts td,
.procs th,
.procs td {
  padding: 4px 2px;
  text-align: left;
  vertical-align: top;
}

.mounts tbody tr {
  cursor: pointer;
}

.mounts tbody tr:hover,
.procs tbody tr:hover {
  background: var(--surface-hover);
}

.mount--on td {
  color: var(--state-running);
}

.used-pill {
  display: inline-block;
  padding: 0 6px;
  border-radius: var(--radius-pill);
  background: var(--state-running-soft);
  color: var(--state-running);
  font-size: 10px;
  font-weight: 700;
}

.linkish {
  border: 0;
  padding: 0;
  background: transparent;
  color: var(--state-info);
  cursor: pointer;
  font-size: 11px;
}

.cmd,
.pid {
  display: block;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.cmd {
  max-width: 180px;
  color: var(--text-strong);
}

.error {
  margin: 0;
  color: var(--state-error);
  font-size: 12px;
}
</style>
