<script setup lang="ts">
import { computed, onMounted, ref, watch } from "vue";

import type {
  HostProcess,
  HostProcessDetails,
  NotifyChannel,
  NotifyChannelId,
  SshSessionId,
} from "../api/generated";
import { useHostMonitorStore } from "../stores/hostMonitor";
import { useNotifyChannelsStore } from "../stores/notifyChannels";
import { resolveWatchTarget, watchReason } from "../utils/processWatch";
import {
  formatPercentMilli,
  formatProcessMem,
  formatUptimeSecs,
} from "../utils/hostMonitor";
import {
  capabilitiesFromDetails,
  mountSource,
  processCapabilities,
  type LogSourceRef,
} from "../utils/processActions";
import HostLogPane from "./HostLogPane.vue";
import NotifyChannelForm from "./NotifyChannelForm.vue";
import SelectMenu from "./SelectMenu.vue";

const props = defineProps<{
  sessionId: SshSessionId;
  details: HostProcessDetails | null;
  loading: boolean;
  error: string | null;
  pid?: number | null;
  label?: string | null;
  /** Name, program and image known from the list row, shown until the inspect answers. */
  name?: string | null;
  program?: string | null;
  image?: string | null;
}>();

const emit = defineEmits<{
  close: [];
  restart: [];
  stop: [];
  reload: [];
  retry: [];
  kill: [signal: "TERM" | "KILL"];
  openContainer: [containerId: string];
  openPath: [path: string];
  showConnections: [pid: number];
}>();

const monitor = useHostMonitorStore();
const channels = useNotifyChannelsStore();

const caps = computed(() => {
  if (props.details) {
    return capabilitiesFromDetails(props.details);
  }
  return processCapabilities({
    pid: props.pid ?? 0,
    ppid: null,
    user: "",
    cpuPercentMilli: 0,
    memPercentMilli: 0,
    rssBytes: 0,
    state: "",
    etimeSecs: null,
    command: "",
    kind: "process",
    family: "process",
    label: props.label ?? "进程",
    name: props.name ?? null,
    program: props.program ?? null,
    image: props.image ?? null,
    containerId: null,
    unit: null,
  });
});

const process = computed<HostProcess | null>(() => props.details?.process ?? null);

/**
 * What to call this process at the top of the pane. The inspect result knows
 * the most (it can ask the container runtime); the list row is a fine stand-in
 * while that is loading.
 */
const displayName = computed(() => props.details?.process.name ?? props.name ?? null);
const kindLabel = computed(() => props.details?.process.label ?? props.label ?? "进程");

/**
 * The image from `inspect` is authoritative; the one the process list already
 * carried stands in while that slower call is still running.
 */
const imageName = computed(
  () => props.details?.image ?? props.details?.process.image ?? props.image ?? null,
);

const programName = computed(() => props.details?.process.program ?? props.program ?? null);

/**
 * What actually runs, next to the kind: the image for a container, otherwise
 * the jar / script / executable. Hidden when it would only echo the headline
 * or the kind ("Nginx · nginx").
 */
const programLabel = computed(() => {
  const program = imageName.value ?? programName.value;
  if (program === null) {
    return null;
  }
  const lowered = program.toLowerCase();
  if (lowered === displayName.value?.toLowerCase() || lowered === kindLabel.value.toLowerCase()) {
    return null;
  }
  return program;
});

const isContainer = computed(
  () =>
    props.details?.managed?.kind === "container" ||
    (props.details?.process.containerId ?? null) !== null,
);
const listed = computed<HostProcess | null>(() => {
  const pid = process.value?.pid ?? props.pid ?? null;
  if (pid === null) {
    return process.value;
  }
  return monitor.processes.find((item) => item.pid === pid) ?? process.value;
});
const logOpen = computed(() => monitor.logView !== null);

const summary = computed(() => {
  const current = listed.value;
  const details = props.details;
  return {
    user: current?.user || "—",
    state: current?.state || "—",
    cpu: current ? formatPercentMilli(current.cpuPercentMilli) : "—",
    mem: current ? formatProcessMem(current.rssBytes) : "—",
    uptime: formatUptimeSecs(current?.etimeSecs ?? null),
    threads: details?.threads ?? null,
    estab: details?.connectionCount ?? null,
  };
});

const showUnit = computed(() => {
  const details = props.details;
  if (!details?.process.unit) {
    return false;
  }
  return !(details.managed?.kind === "systemd" && details.managed.name === details.process.unit);
});

const showContainer = computed(() => {
  const details = props.details;
  if (!details?.process.containerId) {
    return false;
  }
  return details.managed?.kind !== "container";
});

const managedState = computed(() => {
  const managed = props.details?.managed;
  if (!managed?.state) {
    return "";
  }
  return managed.subState ? `${managed.state} (${managed.subState})` : managed.state;
});

const clientValue = computed(() => {
  const count = summary.value.estab;
  if (count === null) {
    return "—";
  }
  if (count === 0) {
    return "没有";
  }
  return String(count);
});

function openContainer(): void {
  const id = process.value?.containerId;
  if (id) {
    emit("openContainer", id);
  }
}

function openLog(source: LogSourceRef): void {
  void monitor.openLog(props.sessionId, source.source, source.target, source.label);
}

const resolvedWatch = computed(() =>
  props.details === null ? null : resolveWatchTarget(props.details),
);
const activeWatch = computed(() => monitor.watchForDetails(props.details));
const activeChannelName = computed(() =>
  activeWatch.value === null ? null : channels.nameOf(activeWatch.value.channelId),
);
const watchBlocked = computed(() =>
  watchReason(props.details, monitor.snapshotOf(props.sessionId)?.os),
);

/** Channel the next "enable" sends to. Each process picks its own. */
const selectedChannelId = ref<NotifyChannelId | null>(null);
const creatingChannel = ref(false);

// Keep the pick valid as the list changes: default to the only/first channel,
// drop a selection whose channel is gone.
watch(
  () => channels.items,
  (items) => {
    if (selectedChannelId.value !== null && items.some((item) => item.id === selectedChannelId.value)) {
      return;
    }
    selectedChannelId.value = items[0]?.id ?? null;
  },
  { immediate: true },
);

onMounted(() => {
  void channels.ensureLoaded();
});

function channelCreated(channel: NotifyChannel): void {
  creatingChannel.value = false;
  selectedChannelId.value = channel.id;
}

const canEnable = computed(
  () =>
    !monitor.watchBusy &&
    !creatingChannel.value &&
    selectedChannelId.value !== null &&
    watchBlocked.value === null,
);

async function toggleWatch(): Promise<void> {
  if (activeWatch.value) {
    await monitor.disableWatch(props.sessionId, activeWatch.value.id);
    return;
  }
  const pid = props.details?.process.pid ?? props.pid;
  const channelId = selectedChannelId.value;
  if (pid && channelId !== null) {
    await monitor.enableWatch(props.sessionId, pid, channelId);
  }
}
</script>

<template>
  <aside class="detail scroll-y" :class="{ 'is-log': logOpen }" aria-label="进程详情">
    <header class="detail-head">
      <div class="identity">
        <strong v-if="displayName" class="name" :title="displayName">{{ displayName }}</strong>
        <span class="kind" :data-family="caps.family">{{ kindLabel }}</span>
        <span v-if="programLabel" class="program mono" :title="programLabel">{{ programLabel }}</span>
        <span class="pid mono" :class="{ muted: displayName }">PID {{ details?.process.pid ?? pid ?? "" }}</span>
        <span v-if="listed?.ppid != null" class="parent muted">父进程 {{ listed.ppid }}</span>
      </div>
      <span class="detail-actions">
        <button
          v-if="caps.canReload"
          type="button"
          class="button button--small"
          :disabled="loading || !details"
          @click="emit('reload')"
        >
          重载
        </button>
        <button
          v-if="caps.canRestart"
          type="button"
          class="button button--small"
          :disabled="loading || !details"
          @click="emit('restart')"
        >
          重启
        </button>
        <button
          v-if="caps.canStop"
          type="button"
          class="button button--small"
          :disabled="loading || !details"
          @click="emit('stop')"
        >
          停止
        </button>
        <button
          v-if="!caps.canStop && caps.canKill"
          type="button"
          class="button button--small"
          :disabled="loading || !details"
          @click="emit('kill', 'TERM')"
        >
          结束
        </button>
        <button type="button" class="button button--small" @click="emit('close')">关闭详情</button>
      </span>
    </header>
    <p class="hint muted">{{ caps.familyHint }}</p>
    <p v-if="loading && !logOpen" class="muted">正在读取 /proc …</p>
    <p v-if="error && !logOpen" class="error" role="alert">
      {{ error }}
      <button type="button" class="button button--small" :disabled="loading" @click="emit('retry')">重试</button>
    </p>

    <HostLogPane
      v-if="monitor.logView"
      :title="monitor.logView.title"
      :text="monitor.logView.text"
      :loading="monitor.logLoading"
      :error="monitor.logError"
      :follow="monitor.logFollow"
      @close="monitor.clearLog()"
      @refresh="monitor.refreshLog(sessionId)"
      @update:follow="monitor.setLogFollow($event)"
    />

    <div v-else-if="details && !loading" class="body">
      <section class="group runtime" aria-label="运行信息">
        <header class="group-head">
          <h3>运行信息</h3>
          <span v-if="isContainer" class="state-pill">容器</span>
        </header>
        <div class="paths">
          <div v-if="displayName" class="path-row">
            <span class="path-k">{{ isContainer ? "容器名称" : "名称" }}</span>
            <span class="path-v mono" :title="displayName">{{ displayName }}</span>
          </div>
          <div v-if="imageName" class="path-row">
            <span class="path-k">镜像名称</span>
            <span class="path-v mono image" :title="imageName">{{ imageName }}</span>
          </div>
          <div v-else-if="isContainer" class="path-row">
            <span class="path-k">镜像名称</span>
            <span class="path-v muted">
              读不到——登录用户没有 docker 权限：在主机设置里填 sudo 密码、配置免密 sudo，或加入 docker 组后重连
            </span>
          </div>
          <div v-if="programName" class="path-row">
            <span class="path-k">运行程序</span>
            <span class="path-v mono" :title="programName">{{ programName }}</span>
          </div>
          <div v-else-if="details.exe" class="path-row">
            <span class="path-k">运行程序</span>
            <span class="path-v mono" :title="details.exe">{{ details.exe }}</span>
          </div>
        </div>
      </section>

      <section class="group" aria-label="告警">
        <header class="group-head">
          <h3>告警</h3>
          <span v-if="activeWatch" class="state-pill">已开启</span>
        </header>
        <p v-if="resolvedWatch" class="meta mono">看守 {{ resolvedWatch.label }}（{{ resolvedWatch.target.split("\n")[0] }}）</p>

        <template v-if="activeWatch">
          <p class="meta">
            异常或掉线时发到钉钉「<strong class="channel-name">{{ activeChannelName ?? "…" }}</strong>」。
            装在这台服务器上，本机关机也会发。进程重启会自动续上；整机宕机当时发不出。
          </p>
          <p v-if="activeWatch.lastError" class="meta">{{ activeWatch.lastError }}</p>
          <p v-if="monitor.watchError" class="error">{{ monitor.watchError }}</p>
          <button
            type="button"
            class="button button--small"
            :disabled="monitor.watchBusy"
            @click="toggleWatch"
          >
            关闭异常通知
          </button>
        </template>

        <p v-else-if="watchBlocked" class="meta">{{ watchBlocked }}</p>

        <template v-else>
          <p class="meta">
            装在这台服务器上，本机关机也会发钉钉。进程重启会自动续上；整机宕机当时发不出。
          </p>
          <div v-if="channels.items.length" class="channel-pick">
            <label class="meta" for="watch-channel">发到</label>
            <SelectMenu
              id="watch-channel"
              class="channel-select"
              :model-value="selectedChannelId ?? ''"
              :disabled="creatingChannel || selectedChannelId === null"
              :options="channels.items.map((channel) => ({ value: channel.id, label: channel.name }))"
              @update:model-value="selectedChannelId = $event"
            />
            <button
              v-if="!creatingChannel"
              type="button"
              class="act"
              title="再加一个钉钉群机器人"
              @click="creatingChannel = true"
            >
              新建渠道
            </button>
          </div>
          <p v-else-if="channels.loaded && !creatingChannel" class="meta">
            还没有钉钉通知渠道。
            <button type="button" class="act" @click="creatingChannel = true">现在建一个</button>
          </p>
          <NotifyChannelForm
            v-if="creatingChannel"
            :channel="null"
            compact
            @saved="channelCreated"
            @cancel="creatingChannel = false"
          />
          <p v-if="monitor.watchError" class="error">{{ monitor.watchError }}</p>
          <button
            type="button"
            class="button button--small"
            :disabled="!canEnable"
            @click="toggleWatch"
          >
            开启异常/掉线通知
          </button>
        </template>
      </section>

      <section class="group" aria-label="资源">
        <div class="metrics">
          <div class="metric">
            <span class="metric-k">CPU</span>
            <strong class="metric-v">{{ summary.cpu }}</strong>
          </div>
          <div class="metric">
            <span class="metric-k">内存</span>
            <strong class="metric-v">{{ summary.mem }}</strong>
          </div>
          <div class="metric">
            <span class="metric-k">线程</span>
            <strong class="metric-v">{{ summary.threads ?? "—" }}</strong>
          </div>
          <div class="metric">
            <span class="metric-k">用户</span>
            <strong class="metric-v">{{ summary.user }}</strong>
          </div>
          <div class="metric">
            <span class="metric-k">STAT</span>
            <strong class="metric-v">{{ summary.state }}</strong>
          </div>
          <div class="metric">
            <span class="metric-k">已运行</span>
            <strong class="metric-v">{{ summary.uptime }}</strong>
          </div>
        </div>
      </section>

      <section v-if="details.managed" class="group">
        <header class="group-head">
          <h3>{{ details.managed.kind === "container" ? "容器" : "systemd" }}</h3>
          <span v-if="managedState" class="state-pill">{{ managedState }}</span>
        </header>
        <p class="managed-name mono">{{ details.managed.name }}</p>
        <p v-if="details.managed.enabled || details.managed.restarts !== null || details.managed.health || details.managed.startedAt" class="meta">
          <template v-if="details.managed.enabled">{{ details.managed.enabled }}</template>
          <template v-if="details.managed.restarts !== null"> · 重启 {{ details.managed.restarts }} 次</template>
          <template v-if="details.managed.exitStatus !== null"> · 退出码 {{ details.managed.exitStatus }}</template>
          <template v-if="details.managed.health"> · 健康 {{ details.managed.health }}</template>
          <template v-if="details.managed.startedAt"> · {{ details.managed.startedAt }}</template>
        </p>
        <div v-if="details.managed.fragmentPath" class="paths">
          <div class="path-row">
            <span class="path-k">文件</span>
            <span class="path-v mono" :title="details.managed.fragmentPath">{{ details.managed.fragmentPath }}</span>
            <button type="button" class="act" @click="emit('openPath', details.managed.fragmentPath)">打开</button>
          </div>
        </div>
        <button
          v-if="details.managed.kind === 'container' && details.process.containerId"
          type="button"
          class="act"
          @click="openContainer"
        >
          容器详情
        </button>
      </section>

      <section class="group">
        <header class="group-head">
          <h3>端口</h3>
          <button
            type="button"
            class="act"
            title="打开这个进程的连接列表：监听地址和对端 IP"
            @click="details.process.pid && emit('showConnections', details.process.pid)"
          >
            看谁连了上来
          </button>
        </header>
        <div class="paths">
          <div class="path-row">
            <span class="path-k">在听</span>
            <div class="chips">
              <span v-for="addr in details.listenAddresses" :key="addr" class="chip mono">{{ addr }}</span>
              <span v-if="!details.listenAddresses.length" class="muted">没有</span>
            </div>
          </div>
          <div class="path-row">
            <span class="path-k">客户端</span>
            <strong class="path-v">{{ clientValue }}</strong>
          </div>
        </div>
      </section>

      <section class="group">
        <h3>路径</h3>
        <div class="paths">
          <div class="path-row">
            <span class="path-k">命令</span>
            <span class="path-v mono" :title="details.fullCommand || details.process.command">{{
              details.fullCommand || details.process.command || "—"
            }}</span>
          </div>
          <div class="path-row">
            <span class="path-k">目录</span>
            <span class="path-v mono">{{ details.cwd ?? "—" }}</span>
          </div>
          <div class="path-row">
            <span class="path-k">程序</span>
            <span class="path-v mono" :title="details.exe ?? ''">{{ details.exe ?? "—" }}</span>
          </div>
          <div v-if="showUnit" class="path-row">
            <span class="path-k">单元</span>
            <span class="path-v mono">{{ details.process.unit }}</span>
          </div>
          <button v-if="showContainer" type="button" class="path-row is-action" @click="openContainer">
            <span class="path-k">容器</span>
            <span class="path-v mono">{{ details.process.containerId }}</span>
            <span class="act">详情</span>
          </button>
        </div>
      </section>

      <section v-if="details.configPaths.length" class="group">
        <h3>配置</h3>
        <div class="paths">
          <div v-for="path in details.configPaths" :key="path" class="path-row path-row--bare">
            <span class="path-v mono" :title="path">{{ path }}</span>
            <button type="button" class="act" @click="emit('openPath', path)">打开</button>
          </div>
        </div>
      </section>

      <section class="group">
        <h3>日志</h3>
        <div v-if="caps.logs.length" class="paths">
          <div
            v-for="item in caps.logs"
            :key="`${item.source}:${item.target}`"
            class="path-row path-row--bare"
          >
            <span class="path-v mono" :title="item.label">{{ item.label }}</span>
            <button type="button" class="act" @click="openLog(item)">实时日志</button>
          </div>
        </div>
        <p v-else class="muted">未发现日志文件</p>
      </section>

      <section v-if="details.mounts.length" class="group">
        <h3>挂载</h3>
        <div class="paths">
          <div v-for="mount in details.mounts" :key="mount" class="path-row path-row--bare">
            <span class="path-v mono">{{ mount }}</span>
            <button
              v-if="mountSource(mount)"
              type="button"
              class="act"
              @click="emit('openPath', mountSource(mount)!)"
            >
              打开
            </button>
          </div>
        </div>
      </section>

      <section v-if="Object.keys(details.env).length" class="group">
        <h3>环境</h3>
        <p v-for="(value, key) in details.env" :key="key" class="mono env">{{ key }}={{ value }}</p>
      </section>
    </div>
  </aside>
</template>

<style scoped>
.detail {
  display: flex;
  flex-direction: column;
  min-width: 320px;
  max-width: 400px;
  padding: var(--space-3);
  border-left: 1px solid var(--line-soft);
  background: var(--surface-raised);
}

.detail.is-log {
  min-width: 440px;
  max-width: 560px;
}

.detail-head {
  display: flex;
  align-items: flex-start;
  justify-content: space-between;
  gap: var(--space-2);
}

.identity {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 6px;
  min-width: 0;
}

.name {
  flex-basis: 100%;
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  font-size: 15px;
  font-weight: 700;
  line-height: 1.3;
}

.program {
  min-width: 0;
  max-width: 100%;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  font-size: 12px;
  font-weight: 600;
}

.image {
  color: var(--state-done);
  font-weight: 650;
}

.pid,
.parent {
  font-size: 11px;
}

.detail-actions {
  display: flex;
  flex-shrink: 0;
  flex-wrap: wrap;
  justify-content: flex-end;
  gap: var(--space-1);
}

.hint {
  margin: 6px 0 0;
  font-size: 11px;
  line-height: 1.4;
}

.body {
  display: grid;
  gap: 14px;
  margin-top: var(--space-3);
}

.group {
  display: grid;
  gap: 8px;
}

.group + .group {
  padding-top: 12px;
  border-top: 1px solid var(--line-soft);
}

.group h3,
.group-head h3 {
  margin: 0;
  color: var(--text-muted);
  font-size: 11px;
  font-weight: 700;
  letter-spacing: 0.04em;
}

.group-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--space-2);
}

.metrics {
  display: grid;
  grid-template-columns: repeat(3, minmax(0, 1fr));
  gap: 6px;
}

.metric {
  min-width: 0;
  padding: 7px 8px;
  border-radius: 8px;
  background: var(--surface-sunken);
}

.metric-k {
  display: block;
  color: var(--text-muted);
  font-size: 10px;
  font-weight: 700;
  letter-spacing: 0.04em;
}

.metric-v {
  display: block;
  margin-top: 2px;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  font-size: 13px;
  font-weight: 650;
  font-variant-numeric: tabular-nums;
}

.managed-name {
  margin: 0;
  font-size: 13px;
  font-weight: 650;
}

.meta {
  margin: 0;
  color: var(--text-muted);
  font-size: 11px;
}

.state-pill {
  display: inline-flex;
  align-items: center;
  padding: 1px 6px;
  border-radius: var(--radius-sm);
  background: var(--state-running-soft);
  color: var(--state-running);
  font-size: 10px;
  font-weight: 700;
}

.channel-name {
  color: var(--text-default);
}

.channel-pick {
  display: flex;
  align-items: center;
  gap: 8px;
}

.channel-pick .meta {
  flex-shrink: 0;
}

.channel-select {
  flex: 1;
  min-width: 0;
  min-height: 28px;
  padding: 2px 8px;
  font-size: 12px;
}

.chips {
  display: flex;
  flex-wrap: wrap;
  gap: 6px;
  min-width: 0;
}

.chip {
  padding: 2px 7px;
  border-radius: 6px;
  background: var(--surface-sunken);
  font-size: 12px;
}

.paths {
  display: grid;
  gap: 2px;
}

.path-row {
  display: grid;
  grid-template-columns: 48px minmax(0, 1fr) auto;
  align-items: start;
  gap: 8px;
  width: 100%;
  margin: 0;
  padding: 5px 6px;
  border-radius: 6px;
}

.path-row--bare {
  grid-template-columns: minmax(0, 1fr) auto;
}

button.path-row {
  border: 0;
  background: transparent;
  color: inherit;
  cursor: pointer;
  text-align: left;
}

.path-row.is-action:hover {
  background: var(--surface-hover);
}

.path-k {
  color: var(--text-muted);
  font-size: 11px;
  line-height: 1.45;
}

.path-v {
  min-width: 0;
  overflow-wrap: anywhere;
  font-size: 12px;
  line-height: 1.45;
}

.env {
  margin: 0;
  overflow-wrap: anywhere;
  font-size: 12px;
}

.act {
  flex-shrink: 0;
  border: 0;
  padding: 0;
  background: none;
  color: var(--state-info);
  cursor: pointer;
  font-size: 12px;
  line-height: 1.45;
}

.act:hover {
  text-decoration: underline;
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

.error {
  color: var(--state-error);
  font-size: 12px;
}
</style>
