<script setup lang="ts">
import { computed } from "vue";

import type { HostContainerDetails, HostProcess, SshSessionId } from "../api/generated";
import { useHostMonitorStore } from "../stores/hostMonitor";
import { logSourcesForContainer, mountSource, type LogSourceRef } from "../utils/processActions";
import HostLogPane from "./HostLogPane.vue";

const props = defineProps<{
  sessionId: SshSessionId;
  details: HostContainerDetails | null;
  loading: boolean;
  error: string | null;
}>();

const emit = defineEmits<{
  close: [];
  back: [];
  retry: [];
  restart: [];
  stop: [];
  openProcess: [process: HostProcess];
  openPath: [path: string];
}>();

const monitor = useHostMonitorStore();
const logs = computed(() => (props.details ? logSourcesForContainer(props.details) : []));

function runtimeLabel(runtime: string): string {
  if (runtime === "docker") {
    return "Docker";
  }
  if (runtime === "podman") {
    return "Podman";
  }
  return "容器";
}

function openLog(source: LogSourceRef): void {
  void monitor.openLog(props.sessionId, source.source, source.target, source.label);
}
</script>

<template>
  <aside class="detail scroll-y" :class="{ 'is-log': monitor.logView }" aria-label="容器详情">
    <header class="detail-head">
      <div class="identity">
        <span class="kind" data-family="container">{{ runtimeLabel(details?.runtime ?? "container") }}</span>
        <strong>{{ details?.name || details?.id || "" }}</strong>
      </div>
      <span class="detail-actions">
        <button type="button" class="button button--small" @click="emit('back')">返回进程</button>
        <button
          type="button"
          class="button button--small"
          :disabled="loading || !details"
          @click="emit('restart')"
        >
          重启
        </button>
        <button
          type="button"
          class="button button--small"
          :disabled="loading || !details"
          @click="emit('stop')"
        >
          停止
        </button>
        <button type="button" class="button button--small" @click="emit('close')">关闭详情</button>
      </span>
    </header>
    <p class="hint muted">容器操作会作用于其中的全部进程。</p>
    <p v-if="loading && !monitor.logView" class="muted">正在读取容器 …</p>
    <p v-if="error && !monitor.logView" class="error" role="alert">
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
      <section class="group">
        <header class="group-head">
          <h3>状态</h3>
          <span v-if="details.status" class="state-pill">{{ details.status }}</span>
        </header>
        <p class="meta">
          <span class="mono">{{ details.id }}</span>
          <template v-if="details.health"> · 健康 {{ details.health }}</template>
          <template v-if="details.restartCount !== null"> · 重启 {{ details.restartCount }} 次</template>
        </p>
        <p v-if="details.startedAt" class="meta">启动 {{ details.startedAt }}</p>
      </section>

      <section v-if="details.image || details.cwd" class="group">
        <h3>路径</h3>
        <div class="paths">
          <div v-if="details.image" class="path-row">
            <span class="path-k">镜像</span>
            <span class="path-v mono">{{ details.image }}</span>
          </div>
          <div v-if="details.cwd" class="path-row">
            <span class="path-k">目录</span>
            <span class="path-v mono">{{ details.cwd }}</span>
          </div>
        </div>
      </section>

      <section class="group">
        <h3>网络</h3>
        <div class="chips">
          <span v-for="addr in details.listenAddresses" :key="addr" class="chip mono">{{ addr }}</span>
          <span v-if="!details.listenAddresses.length" class="muted">未监听端口</span>
        </div>
      </section>

      <section class="group">
        <h3>日志</h3>
        <div class="paths">
          <div v-for="item in logs" :key="`${item.source}:${item.target}`" class="path-row path-row--bare">
            <span class="path-v mono" :title="item.label">{{ item.label }}</span>
            <button type="button" class="act" @click="openLog(item)">实时日志</button>
          </div>
        </div>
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

      <section class="group">
        <h3>容器内进程</h3>
        <ul v-if="details.members.length" class="members">
          <li v-for="member in details.members" :key="member.pid">
            <button type="button" class="member" @click="emit('openProcess', member)">
              <span class="kind" :data-family="member.family">{{ member.label }}</span>
              <span class="mono">PID {{ member.pid }}</span>
              <span class="cmd" :title="member.command">{{ member.command }}</span>
            </button>
          </li>
        </ul>
        <p v-else class="muted">当前列表里没有这个容器的进程</p>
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

.chips {
  display: flex;
  flex-wrap: wrap;
  gap: 6px;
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
  grid-template-columns: 36px minmax(0, 1fr) auto;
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

.members {
  margin: 0;
  padding: 0;
  list-style: none;
  display: grid;
  gap: 6px;
}

.member {
  display: grid;
  gap: 2px;
  width: 100%;
  padding: 8px;
  border: 0;
  border-radius: 8px;
  background: var(--surface-sunken);
  text-align: left;
  cursor: pointer;
}

.member:hover {
  background: var(--surface-hover);
}

.cmd {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  color: var(--text-muted);
  font-size: 11px;
}

.kind {
  display: inline-flex;
  align-items: center;
  width: fit-content;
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
