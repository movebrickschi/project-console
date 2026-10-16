<script setup lang="ts">
import { computed, onMounted, ref } from "vue";
import { useRouter } from "vue-router";

import { toDaemonError } from "../api/errors";
import type { Host } from "../api/generated";
import { useHostsStore } from "../stores/hosts";
import { useSftpStore } from "../stores/sftp";
import { useSshSessionsStore } from "../stores/sshSessions";
import { useUiStore } from "../stores/ui";
import AppIcon from "./AppIcon.vue";
import EmptyState from "./EmptyState.vue";
import ErrorNotice from "./ErrorNotice.vue";
import HostFormDialog from "./HostFormDialog.vue";
import LoadingState from "./LoadingState.vue";

/**
 * Xterminal 式开场：左侧主机列表，点一下就开终端或文件管理。
 * 终端页 / 文件页没有会话时铺在工作区里，避免再绕去主机表。
 */
const props = defineProps<{ mode: "ssh" | "sftp" }>();

const hosts = useHostsStore();
const sshSessions = useSshSessionsStore();
const sftp = useSftpStore();
const ui = useUiStore();
const router = useRouter();

const query = ref("");
const formOpen = ref(false);
const busyId = ref<string | null>(null);

const heading = computed(() => (props.mode === "ssh" ? "打开终端" : "打开文件管理"));
const hint = computed(() =>
  props.mode === "ssh"
    ? "点一台主机打开 SSH 终端，会话会出现在顶部标签栏。本机 PowerShell 在侧栏「本地」。"
    : "点一台主机打开远程文件管理，会话会出现在顶部标签栏。",
);
const primaryLabel = computed(() => (props.mode === "ssh" ? "连接" : "文件"));

const visibleGroups = computed(() => {
  const needle = query.value.trim().toLocaleLowerCase();
  const matched =
    needle === ""
      ? hosts.items
      : hosts.items.filter((host) => {
          const haystack = [host.name, host.address, host.username, host.group, ...host.tags]
            .join("\n")
            .toLocaleLowerCase();
          return haystack.includes(needle);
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
    .map(([group, items]) => ({ group, hosts: items }));
});

onMounted(() => {
  void hosts.ensureLoaded();
});

async function openPrimary(host: Host): Promise<void> {
  if (busyId.value !== null) {
    return;
  }
  busyId.value = host.id;
  try {
    if (props.mode === "ssh") {
      await sshSessions.open(host);
      if (router.currentRoute.value.name !== "hosts") {
        await router.push({ name: "hosts" });
      }
    } else {
      await sftp.openForHost(host.id);
      if (router.currentRoute.value.name !== "hosts") {
        await router.push({ name: "hosts" });
      }
    }
  } catch (caught) {
    const action = props.mode === "ssh" ? "连接" : "打开文件管理";
    ui.reportError(toDaemonError(caught), `${action}「${host.name}」失败`);
  } finally {
    busyId.value = null;
  }
}

async function openSecondary(host: Host): Promise<void> {
  if (busyId.value !== null) {
    return;
  }
  busyId.value = host.id;
  try {
    if (props.mode === "ssh") {
      await sftp.openForHost(host.id);
      await router.push({ name: "hosts" });
    } else {
      await sshSessions.open(host);
      await router.push({ name: "hosts" });
    }
  } catch (caught) {
    const action = props.mode === "ssh" ? "打开文件管理" : "连接";
    ui.reportError(toDaemonError(caught), `${action}「${host.name}」失败`);
  } finally {
    busyId.value = null;
  }
}

function secondaryLabel(host: Host): string {
  return props.mode === "ssh"
    ? `打开「${host.name}」的文件管理`
    : `打开「${host.name}」的终端`;
}
</script>

<template>
  <div class="launcher">
    <aside class="host-pane">
      <header class="pane-header">
        <div>
          <h1>{{ heading }}</h1>
          <p class="muted">{{ hosts.items.length }} 台主机</p>
        </div>
        <button type="button" class="button button--primary button--small" @click="formOpen = true">
          新增主机
        </button>
      </header>

      <div class="field">
        <label class="visually-hidden" for="launcher-host-search">搜索主机</label>
        <input
          id="launcher-host-search"
          v-model="query"
          class="input"
          type="search"
          placeholder="搜索名称、地址、用户或分组"
        />
      </div>

      <ErrorNotice v-if="hosts.error" :error="hosts.error" @retry="hosts.refresh()" />
      <LoadingState v-else-if="hosts.loading && !hosts.loaded" />
      <div v-else-if="hosts.items.length === 0" class="host-empty">
        <EmptyState title="还没有登记主机" description="先加一台服务器，再从这里打开终端或文件管理。">
          <button type="button" class="button button--primary" @click="formOpen = true">
            新增主机
          </button>
        </EmptyState>
      </div>
      <div v-else-if="visibleGroups.length === 0" class="host-empty">
        <EmptyState title="没有符合条件的主机" description="换个关键词，或清除搜索后再试。">
          <button type="button" class="button" @click="query = ''">清除搜索</button>
        </EmptyState>
      </div>
      <div v-else class="host-list" role="list">
        <section v-for="section in visibleGroups" :key="section.group || '·'" class="host-group">
          <h2 class="host-group-title">{{ section.group === "" ? "未分组" : section.group }}</h2>
          <!-- Sibling buttons: the secondary action used to be a span nested in
               the row button, unreachable by keyboard. -->
          <div v-for="host in section.hosts" :key="host.id" class="host-item" role="listitem">
            <button
              type="button"
              class="host-row"
              :disabled="busyId !== null"
              :title="`${host.username}@${host.address}:${host.port}`"
              @click="openPrimary(host)"
            >
              <span class="host-copy">
                <strong class="host-name">{{ host.name }}</strong>
                <span class="host-endpoint muted">
                  {{ host.username }}@{{ host.address }}:{{ host.port }}
                </span>
              </span>
              <span class="host-primary">{{ busyId === host.id ? "打开中…" : primaryLabel }}</span>
            </button>
            <button
              type="button"
              class="host-secondary"
              :disabled="busyId !== null"
              :aria-label="secondaryLabel(host)"
              :title="secondaryLabel(host)"
              @click="openSecondary(host)"
            >
              <AppIcon :name="mode === 'ssh' ? 'files' : 'terminal'" />
            </button>
          </div>
        </section>
      </div>
    </aside>

    <div class="hint-pane" aria-hidden="true">
      <p class="hint-kicker">CONSOLE</p>
      <p class="hint-title">{{ heading }}</p>
      <p class="hint-body muted">{{ hint }}</p>
    </div>

    <HostFormDialog :open="formOpen" :host="null" @close="formOpen = false" />
  </div>
</template>

<style scoped>
.launcher {
  display: grid;
  grid-template-columns: minmax(260px, 340px) minmax(0, 1fr);
  height: 100%;
  min-height: 0;
  background: var(--surface-app);
}

.host-pane {
  display: grid;
  grid-template-rows: auto auto minmax(0, 1fr);
  gap: var(--space-3);
  min-width: 0;
  min-height: 0;
  padding: var(--space-4);
  background: var(--surface-raised);
}

.pane-header {
  display: flex;
  align-items: flex-start;
  justify-content: space-between;
  gap: var(--space-2);
}

.pane-header h1 {
  font-size: 16px;
}

.host-empty,
.host-list {
  min-height: 0;
  overflow: auto;
}

.host-empty {
  display: grid;
  align-content: start;
}

.host-group + .host-group {
  margin-top: var(--space-3);
}

.host-group-title {
  margin-bottom: var(--space-1);
  color: var(--text-muted);
  font-size: 11px;
  font-weight: 700;
  letter-spacing: 0.06em;
  text-transform: uppercase;
}

.host-item {
  display: flex;
  align-items: center;
  gap: var(--space-1);
}

.host-row {
  flex: 1;
  min-width: 0;
  display: flex;
  align-items: center;
  gap: var(--space-2);
  width: 100%;
  padding: var(--space-2);
  border: 1px solid transparent;
  border-radius: var(--radius-sm);
  background: transparent;
  color: inherit;
  text-align: left;
  cursor: pointer;
  transition:
    background var(--transition),
    border-color var(--transition);
}

.host-row:hover:not(:disabled) {
  background: var(--surface-hover);
}

.host-copy {
  display: grid;
  flex: 1;
  min-width: 0;
  gap: 1px;
}

.host-name,
.host-endpoint {
  overflow: hidden;
  white-space: nowrap;
  text-overflow: ellipsis;
}

.host-name {
  font-size: 13px;
}

.host-endpoint {
  font-size: 11px;
}

.host-primary {
  color: var(--accent);
  font-size: 12px;
  font-weight: 700;
}

.host-secondary {
  flex: none;
  padding: 0;
  border: 0;
  background: transparent;
  cursor: pointer;
  display: grid;
  place-items: center;
  width: 28px;
  height: 28px;
  border-radius: var(--radius-sm);
  color: var(--text-muted);
}

.host-secondary:disabled {
  cursor: default;
  opacity: 0.5;
}

.host-secondary:hover:not(:disabled) {
  color: var(--text-default);
  background: var(--surface-active);
}

.hint-pane {
  display: grid;
  align-content: center;
  justify-items: start;
  gap: var(--space-2);
  min-width: 0;
  padding: var(--space-6);
}

.hint-kicker {
  color: var(--text-muted);
  font-size: 11px;
  font-weight: 700;
  letter-spacing: 0.16em;
}

.hint-title {
  color: var(--text-strong);
  font-size: 22px;
  font-weight: 700;
}

.hint-body {
  max-width: 28em;
  font-size: 13px;
}
</style>
