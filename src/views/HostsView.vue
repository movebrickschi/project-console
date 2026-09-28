<script setup lang="ts">
import { computed, onMounted, ref } from "vue";
import { api } from "../api/client";
import { toDaemonError } from "../api/errors";
import type { CreateHostParams, Host, HostId, ProcessWatch } from "../api/generated";
import EmptyState from "../components/EmptyState.vue";
import SshWorkspace from "../components/SshWorkspace.vue";
import ErrorNotice from "../components/ErrorNotice.vue";
import HostFormDialog from "../components/HostFormDialog.vue";
import LoadingState from "../components/LoadingState.vue";
import ConfirmDialog from "../components/ConfirmDialog.vue";
import { useConnectionStore } from "../stores/connection";
import { useHostsStore } from "../stores/hosts";
import { useSftpStore } from "../stores/sftp";
import { useSshSessionsStore } from "../stores/sshSessions";
import { useUiStore } from "../stores/ui";
import { formatTimestamp } from "../utils/format";
import {
  downloadTextFile,
  parseHostSessionJson,
  planHostImport,
  serializeHostSessionJson,
} from "../utils/hostSessionJson";

const hosts = useHostsStore();
const connection = useConnectionStore();
const sshSessions = useSshSessionsStore();
const sftp = useSftpStore();
const ui = useUiStore();
const formOpen = ref(false);
const editing = ref<Host | null>(null);
const deleting = ref<Host | null>(null);
const deleteWatches = ref<ProcessWatch[]>([]);
const busy = ref(false);
const connectingId = ref<string | null>(null);
const openingFilesId = ref<string | null>(null);
const fileInput = ref<HTMLInputElement | null>(null);
const importing = ref(false);
const exporting = ref(false);
const pendingImport = ref<CreateHostParams[] | null>(null);
const pendingSkip = ref(0);

const hasWorkspaceSessions = computed(
  () => sshSessions.sessions.length > 0 || sftp.tabSessions.length > 0,
);

const importOpen = computed(() => pendingImport.value !== null);
const importMessage = computed(() => {
  const count = pendingImport.value?.length ?? 0;
  return `将导入 ${count} 台主机。`;
});
const importDetail = computed(() => {
  const skipped = pendingSkip.value;
  const withSecret = pendingImport.value?.filter((item) => item.secret !== null).length ?? 0;
  const parts: string[] = [];
  if (skipped > 0) {
    parts.push(`已跳过 ${skipped} 台与现有记录相同的主机（同地址、端口和用户名）。`);
  }
  parts.push(
    withSecret > 0
      ? `其中 ${withSecret} 台带有密码，会写入系统凭据库。`
      : "JSON 里没有密码时，导入后需要在编辑里补上凭据。",
  );
  return parts.join(" ");
});

function openCreate(): void {
  editing.value = null;
  formOpen.value = true;
}

function openImport(): void {
  fileInput.value?.click();
}

async function onImportFile(event: Event): Promise<void> {
  const input = event.target as HTMLInputElement;
  const file = input.files?.[0];
  input.value = "";
  if (file === undefined) {
    return;
  }
  let text: string;
  try {
    text = await file.text();
  } catch {
    ui.notify("error", "读取文件失败");
    return;
  }
  try {
    const parsed = parseHostSessionJson(text);
    const existing = await api.listHosts({ query: null });
    const plan = planHostImport(parsed.drafts, existing.items);
    if (plan.toCreate.length === 0) {
      if (plan.skippedDuplicate > 0) {
        ui.notify("info", "没有新主机可导入", `已跳过 ${plan.skippedDuplicate} 台重复主机`);
      } else {
        ui.notify("error", "文件里没有识别到 SSH 主机");
      }
      return;
    }
    pendingImport.value = plan.toCreate;
    pendingSkip.value = plan.skippedDuplicate;
  } catch (caught) {
    const message = caught instanceof Error ? caught.message : "导入失败";
    ui.notify("error", `导入失败：${message}`);
  }
}

function cancelImport(): void {
  pendingImport.value = null;
  pendingSkip.value = 0;
}

async function confirmImport(): Promise<void> {
  const params = pendingImport.value;
  if (params === null || importing.value) {
    return;
  }
  importing.value = true;
  try {
    const result = await hosts.importMany(params);
    pendingImport.value = null;
    pendingSkip.value = 0;
    const parts = [`已导入 ${result.created} 台主机`];
    if (result.failed > 0) {
      parts.push(`失败 ${result.failed} 台`);
    }
    ui.notify(result.failed > 0 ? "info" : "success", parts.join("，"));
  } catch (caught) {
    ui.reportError(toDaemonError(caught), "导入失败");
  } finally {
    importing.value = false;
  }
}

async function exportHosts(): Promise<void> {
  if (exporting.value) {
    return;
  }
  exporting.value = true;
  try {
    const result = await api.listHosts({ query: null });
    if (result.items.length === 0) {
      ui.notify("info", "没有可导出的主机");
      return;
    }
    downloadTextFile("ssh-sessions.json", serializeHostSessionJson(result.items), "application/json");
    ui.notify(
      "success",
      `已导出 ${result.items.length} 台主机`,
      "密码仍留在系统凭据库，不会写入 JSON。其它终端可直接导入这份文件。",
    );
  } catch (caught) {
    ui.reportError(toDaemonError(caught), "导出失败");
  } finally {
    exporting.value = false;
  }
}

function openEdit(host: Host): void {
  editing.value = host;
  formOpen.value = true;
}

async function connect(host: Host): Promise<void> {
  if (connectingId.value !== null) {
    return;
  }
  connectingId.value = host.id;
  try {
    await sshSessions.open(host);
  } catch (caught) {
    ui.reportError(toDaemonError(caught), `连接「${host.name}」失败`);
  } finally {
    connectingId.value = null;
  }
}

/** 打开该主机的文件管理器，初始目录为 home。 */
async function openFiles(host: Host): Promise<void> {
  if (openingFilesId.value !== null) {
    return;
  }
  openingFilesId.value = host.id;
  try {
    await sftp.openForHost(host.id);
  } catch (caught) {
    ui.reportError(toDaemonError(caught), `打开「${host.name}」的文件管理器失败`);
  } finally {
    openingFilesId.value = null;
  }
}

function liveConnectedSession(hostId: HostId) {
  return (
    sshSessions.sessions.find(
      (session) => session.hostId === hostId && session.state === "connected",
    ) ?? null
  );
}

const deleteDetail = computed(() => {
  const parts = ["已保存的凭据会一并从系统凭据库中删除；连到这台主机的会话会被关闭。"];
  const watches = deleteWatches.value;
  if (watches.length === 0) {
    return parts[0] ?? "";
  }
  const names = watches.map((item) => item.label).join("、");
  const host = deleting.value;
  const live = host !== null && liveConnectedSession(host.id) !== null;
  if (live) {
    parts.push(`已开启的告警（${names}）会先从这台服务器卸下。`);
  } else {
    parts.push(`本机还记着告警（${names}）。远端 cron 得先连上这台机器才能卸下，否则删除会被拒绝。`);
  }
  return parts.join(" ");
});

async function requestDelete(host: Host): Promise<void> {
  deleting.value = host;
  deleteWatches.value = [];
  try {
    const result = await api.listProcessWatches({ sessionId: null, hostId: host.id });
    if (deleting.value?.id === host.id) {
      deleteWatches.value = result.items;
    }
  } catch {
    // Listing watches is advisory; deletion can still proceed.
  }
}

function cancelDelete(): void {
  deleting.value = null;
  deleteWatches.value = [];
}

async function confirmDelete(): Promise<void> {
  const host = deleting.value;
  if (host === null) {
    return;
  }
  busy.value = true;
  try {
    // The daemon unwinds the remote cron jobs and closes the sessions as part
    // of the delete, and refuses it outright when it cannot reach the host.
    await hosts.remove(host.id);
    deleting.value = null;
    deleteWatches.value = [];
  } catch (caught) {
    ui.reportError(toDaemonError(caught), "删除失败");
  } finally {
    busy.value = false;
  }
}

function authLabel(host: Host): string {
  return host.authMethod === "password" ? "密码" : "私钥";
}

onMounted(() => {
  void hosts.ensureLoaded();
  // Session state feeds the terminal entry point; warm it here so the badge
  // on the nav and the terminal view agree after a GUI restart.
  void sshSessions.ensureLoaded();
});

async function retryLoad(): Promise<void> {
  if (!connection.isConnected) {
    await connection.reconnect();
  }
  await hosts.refresh();
}
</script>

<template>
  <section class="hosts-page">
    <div
      class="hosts-registry"
      :class="{ 'hosts-registry--compact': hasWorkspaceSessions }"
    >
    <header class="view-header">
      <div>
        <h1>主机</h1>
        <p class="muted">共 {{ hosts.items.length }} 台 SSH 主机</p>
      </div>
      <div class="row row--wrap">
        <button
          type="button"
          class="button"
          :disabled="hosts.loading || importing"
          @click="openImport"
        >
          导入
        </button>
        <button
          type="button"
          class="button"
          :disabled="hosts.loading || exporting"
          @click="exportHosts"
        >
          {{ exporting ? "导出中…" : "导出" }}
        </button>
        <button type="button" class="button" :disabled="hosts.loading" @click="hosts.refresh()">
          刷新
        </button>
        <button type="button" class="button button--primary" @click="openCreate">新增主机</button>
      </div>
    </header>

    <div class="filters card">
      <div class="field search">
        <label class="visually-hidden" for="host-search">搜索主机</label>
        <input
          id="host-search"
          v-model="hosts.query"
          class="input"
          type="search"
          placeholder="按名称、地址、用户、分组或标签搜索"
        />
      </div>
    </div>

    <ErrorNotice v-if="hosts.error" :error="hosts.error" @retry="retryLoad" />
    <LoadingState v-else-if="hosts.loading && !hosts.loaded" />
    <EmptyState
      v-else-if="hosts.isEmpty && hosts.hasFilters"
      title="没有符合条件的主机"
      description="换个关键词，或清除搜索后再试。"
    >
      <button type="button" class="button" @click="hosts.query = ''">清除搜索</button>
    </EmptyState>
    <EmptyState
      v-else-if="hosts.isEmpty"
      title="还没有登记主机"
      description="登记远程服务器后，可直接从这里打开 SSH 终端。也可导入其它终端导出的 JSON。"
    >
      <div class="row">
        <button type="button" class="button" :disabled="importing" @click="openImport">导入 JSON</button>
        <button type="button" class="button button--primary" @click="openCreate">新增主机</button>
      </div>
    </EmptyState>

    <div v-else class="card table-card">
      <table class="hosts-table">
        <thead>
          <tr>
            <th>名称</th>
            <th>地址</th>
            <th>用户</th>
            <th>认证</th>
            <th>标签</th>
            <th>最近连接</th>
            <th class="actions-column"><span class="visually-hidden">操作</span></th>
          </tr>
        </thead>
        <tbody v-for="section in hosts.grouped" :key="section.group || '·'">
          <tr v-if="hosts.grouped.length > 1 || section.group !== ''" class="group-row">
            <th colspan="7" scope="colgroup">{{ section.group === "" ? "未分组" : section.group }}</th>
          </tr>
          <tr v-for="host in section.hosts" :key="host.id">
            <td class="name-cell">
              <strong>{{ host.name }}</strong>
            </td>
            <td class="mono">{{ host.address }}:{{ host.port }}</td>
            <td class="mono">{{ host.username }}</td>
            <td>{{ authLabel(host) }}</td>
            <td>
              <span v-if="host.tags.length === 0" class="muted">—</span>
              <span v-else class="row row--wrap tag-cell">
                <span v-for="tag in host.tags" :key="tag" class="tag">{{ tag }}</span>
              </span>
            </td>
            <td class="muted">{{ formatTimestamp(host.lastConnectedAt) }}</td>
            <td class="actions-cell">
              <button
                type="button"
                class="button button--primary"
                :disabled="connectingId !== null"
                @click="connect(host)"
              >
                {{ connectingId === host.id ? "连接中…" : "连接" }}
              </button>
              <button
                type="button"
                class="button"
                :disabled="openingFilesId !== null"
                @click="openFiles(host)"
              >
                {{ openingFilesId === host.id ? "打开中…" : "文件" }}
              </button>
              <button type="button" class="button" @click="openEdit(host)">编辑</button>
              <button type="button" class="button button--danger" @click="requestDelete(host)">
                删除
              </button>
            </td>
          </tr>
        </tbody>
      </table>
    </div>

    <input
      id="host-import-file"
      ref="fileInput"
      class="visually-hidden"
      type="file"
      accept="application/json,.json"
      aria-label="导入 JSON"
      @change="onImportFile"
    />

    <HostFormDialog :open="formOpen" :host="editing" @close="formOpen = false" />

    <ConfirmDialog
      :open="importOpen"
      title="导入主机"
      :message="importMessage"
      :detail="importDetail"
      confirm-label="导入"
      :busy="importing"
      @confirm="confirmImport"
      @cancel="cancelImport"
    />

    <ConfirmDialog
      :open="deleting !== null"
      title="删除主机"
      :message="`确定删除主机「${deleting?.name ?? ''}」吗？`"
      :detail="deleteDetail"
      confirm-label="删除"
      danger
      :busy="busy"
      @confirm="confirmDelete"
      @cancel="cancelDelete"
    />
    </div>

    <div class="hosts-workspace">
      <SshWorkspace />
    </div>
  </section>
</template>

<style scoped>
.hosts-page {
  display: grid;
  grid-template-rows: auto minmax(0, 1fr);
  height: 100%;
  min-height: 0;
}

.hosts-registry {
  display: grid;
  gap: var(--space-4);
  align-content: start;
  min-height: 0;
  padding: var(--space-4);
  overflow: auto;
}

.hosts-registry--compact {
  max-height: min(42vh, 360px);
  border-bottom: 1px solid var(--line-soft);
}

.hosts-workspace {
  min-height: 0;
  min-width: 0;
  overflow: hidden;
  background: var(--surface-app);
}

.view-header {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--space-3);
}

.filters {
  display: flex;
  flex-wrap: wrap;
  gap: var(--space-2);
  align-items: center;
  padding: var(--space-3);
}

.search {
  flex: 1;
  min-width: 220px;
}

.table-card {
  padding: 0;
  overflow-x: auto;
}

.hosts-table {
  width: 100%;
  border-collapse: collapse;
  font-size: 13px;
}

.hosts-table thead th {
  padding: var(--space-3);
  border-bottom: 1px solid var(--line-soft);
  color: var(--text-muted);
  font-size: 12px;
  font-weight: 600;
  text-align: left;
  white-space: nowrap;
}

.hosts-table td {
  padding: var(--space-2) var(--space-3);
  border-bottom: 1px solid var(--line-soft);
  vertical-align: middle;
}

.hosts-table tbody tr:last-child td {
  border-bottom: none;
}

.group-row th {
  padding: var(--space-2) var(--space-3);
  border-bottom: 1px solid var(--line-soft);
  color: var(--text-muted);
  background: var(--surface-sunken);
  font-size: 11px;
  font-weight: 700;
  letter-spacing: 0.08em;
  text-align: left;
  text-transform: uppercase;
}

.name-cell strong {
  color: var(--text-strong);
}

.tag-cell {
  gap: var(--space-1);
}

.actions-column {
  width: 1%;
}

.actions-cell {
  display: flex;
  gap: var(--space-1);
  justify-content: flex-end;
  white-space: nowrap;
}
</style>
