<script setup lang="ts">
import { computed, onMounted, ref, watch } from "vue";

import { pickLocalImage } from "../api/dialog";

import { api } from "../api/client";
import { toDaemonError, type DaemonError } from "../api/errors";
import type { DaemonInfo, NotifyChannel, Settings, ThemePreference } from "../api/generated";
import ConfirmDialog from "../components/ConfirmDialog.vue";
import ErrorNotice from "../components/ErrorNotice.vue";
import LoadingState from "../components/LoadingState.vue";
import NotifyChannelForm from "../components/NotifyChannelForm.vue";
import SelectMenu from "../components/SelectMenu.vue";
import { useCommandsStore } from "../stores/commands";
import { useConnectionStore } from "../stores/connection";
import { useNotifyChannelsStore } from "../stores/notifyChannels";
import { useProjectsStore } from "../stores/projects";
import { useRunsStore } from "../stores/runs";
import { useSettingsStore } from "../stores/settings";
import { useUiStore } from "../stores/ui";
import { writeClipboard } from "../utils/clipboard";
import { buildDiagnostics, formatDiagnostics } from "../utils/diagnostics";
import { formatBytes, formatDuration, formatTimestamp } from "../utils/format";
import { channelInUseMessage, maskWebhook } from "../utils/notifyChannel";

const MIB = 1_024 * 1_024;
const MIN_STOP_TIMEOUT_MS = 100;
// Same ceiling as a command's own stop timeout: a larger default would make
// every new command form start out invalid.
const MAX_STOP_TIMEOUT_MS = 300_000;
const MAX_FILES_PER_COMMAND = 4_096;
const MAX_RUNS_PER_COMMAND = 10_000;

const settings = useSettingsStore();
const connection = useConnectionStore();
const projects = useProjectsStore();
const commands = useCommandsStore();
const runs = useRunsStore();
const channels = useNotifyChannelsStore();
const ui = useUiStore();

const theme = ref<ThemePreference>("system");
const defaultStopTimeoutMs = ref(10_000);
const launchDaemonAtLogin = ref(false);
const maxFileMib = ref(8);
const maxTotalMib = ref(512);
const maxFilesPerCommand = ref(64);
const maxRunsPerCommand = ref(200);
const terminalBackgroundPath = ref<string | null>(null);
const terminalBackgroundOpacity = ref(14);

const info = ref<DaemonInfo | null>(null);
const infoError = ref<DaemonError | null>(null);
const saveError = ref<DaemonError | null>(null);
const diagnostics = ref<string | null>(null);
const copyState = ref<"idle" | "copied" | "failed">("idle");
const shutdownOpen = ref(false);
const shuttingDown = ref(false);

/** `null` closed; a channel edits it; `"new"` creates one. */
const channelEditor = ref<NotifyChannel | "new" | null>(null);
const channelDeleting = ref<NotifyChannel | null>(null);
const channelDeleteBusy = ref(false);
const channelDeleteError = ref<string | null>(null);

const THEMES: { value: ThemePreference; label: string }[] = [
  { value: "system", label: "跟随系统" },
  { value: "light", label: "浅色" },
  { value: "dark", label: "深色" },
];

interface SettingsForm {
  theme: ThemePreference;
  defaultStopTimeoutMs: number;
  launchDaemonAtLogin: boolean;
  maxFileMib: number;
  maxTotalMib: number;
  maxFilesPerCommand: number;
  maxRunsPerCommand: number;
  terminalBackgroundPath: string | null;
  terminalBackgroundOpacity: number;
}

const formRefs = {
  theme,
  defaultStopTimeoutMs,
  launchDaemonAtLogin,
  maxFileMib,
  maxTotalMib,
  maxFilesPerCommand,
  maxRunsPerCommand,
  terminalBackgroundPath,
  terminalBackgroundOpacity,
};

function formOf(next: Settings): SettingsForm {
  return {
    theme: next.theme,
    defaultStopTimeoutMs: next.defaultStopTimeoutMs,
    launchDaemonAtLogin: next.launchDaemonAtLogin,
    maxFileMib: Math.max(1, Math.round(next.logRetention.maxFileBytes / MIB)),
    maxTotalMib: Math.max(1, Math.round(next.logRetention.maxTotalBytes / MIB)),
    maxFilesPerCommand: next.logRetention.maxFilesPerCommand,
    maxRunsPerCommand: next.maxRunsPerCommand,
    terminalBackgroundPath: next.terminalBackgroundPath,
    terminalBackgroundOpacity: next.terminalBackgroundOpacity,
  };
}

/** The settings the form was last filled from; a field differing from it is an unsaved edit. */
let baseline: SettingsForm | null = null;

/**
 * Fills the form from the daemon's settings. A settings-changed event (another
 * window, the tray, a save elsewhere) only updates fields the operator has not
 * touched, so typing here is never thrown away by an unrelated change.
 */
function apply(next: Settings): void {
  const incoming = formOf(next);
  const previous = baseline;
  let kept = 0;
  for (const key of Object.keys(formRefs) as (keyof SettingsForm)[]) {
    const field = formRefs[key] as { value: SettingsForm[typeof key] };
    const edited = previous !== null && field.value !== previous[key];
    if (edited && field.value !== incoming[key]) {
      kept += 1;
      continue;
    }
    field.value = incoming[key];
  }
  baseline = incoming;
  if (kept > 0) {
    ui.notify("info", "设置已在别处更新", `保留了你在这里尚未保存的 ${kept} 项修改`);
  }
}

const errors = computed(() => {
  const found: Record<string, string> = {};
  if (
    !Number.isInteger(defaultStopTimeoutMs.value) ||
    defaultStopTimeoutMs.value < MIN_STOP_TIMEOUT_MS ||
    defaultStopTimeoutMs.value > MAX_STOP_TIMEOUT_MS
  ) {
    found["defaultStopTimeoutMs"] =
      `需在 ${MIN_STOP_TIMEOUT_MS} 到 ${MAX_STOP_TIMEOUT_MS} 毫秒之间`;
  }
  if (!Number.isInteger(maxFileMib.value) || maxFileMib.value < 1 || maxFileMib.value > 512) {
    found["maxFileBytes"] = "单文件上限需在 1 到 512 MiB 之间";
  }
  if (
    !Number.isInteger(maxTotalMib.value) ||
    maxTotalMib.value < maxFileMib.value ||
    maxTotalMib.value > 65_536
  ) {
    found["maxTotalBytes"] = "总量上限需不小于单文件上限，且不超过 65536 MiB";
  }
  if (
    !Number.isInteger(maxFilesPerCommand.value) ||
    maxFilesPerCommand.value < 1 ||
    maxFilesPerCommand.value > MAX_FILES_PER_COMMAND
  ) {
    found["maxFilesPerCommand"] = `需在 1 到 ${MAX_FILES_PER_COMMAND} 之间`;
  }
  if (
    !Number.isInteger(maxRunsPerCommand.value) ||
    maxRunsPerCommand.value < 1 ||
    maxRunsPerCommand.value > MAX_RUNS_PER_COMMAND
  ) {
    found["maxRunsPerCommand"] = `需在 1 到 ${MAX_RUNS_PER_COMMAND} 之间`;
  }
  if (
    !Number.isInteger(terminalBackgroundOpacity.value) ||
    terminalBackgroundOpacity.value < 0 ||
    terminalBackgroundOpacity.value > 100
  ) {
    found["terminalBackgroundOpacity"] = "需在 0 到 100 之间";
  }
  return found;
});

const isValid = computed(() => Object.keys(errors.value).length === 0);

function errorFor(field: string): string | null {
  const local = errors.value[field];
  if (local !== undefined) {
    return local;
  }
  const remote = saveError.value;
  if (remote?.field === field || remote?.field === `logRetention.${field}`) {
    return remote.message;
  }
  return null;
}

const uptime = computed(() =>
  info.value === null ? "-" : formatDuration(info.value.uptimeMs),
);

async function loadInfo(): Promise<void> {
  if (!connection.isConnected) {
    return;
  }
  try {
    const result = await api.systemInfo();
    info.value = result.info;
    infoError.value = null;
  } catch (caught) {
    infoError.value = toDaemonError(caught);
  }
}

async function pickBackground(): Promise<void> {
  const selected = await pickLocalImage("选择终端背景图片");
  if (typeof selected === "string" && selected !== "") {
    terminalBackgroundPath.value = selected;
  }
}

async function save(): Promise<void> {
  if (!isValid.value) {
    const firstKey = Object.keys(errors.value)[0];
    const message = firstKey === undefined ? "请修正标红的设置项" : errors.value[firstKey];
    ui.notify("error", "设置未保存", message);
    window.setTimeout(() => {
      const invalid = document.querySelector<HTMLElement>(
        '.panel [aria-invalid="true"], .panel .field-error',
      );
      invalid?.focus?.();
      invalid?.scrollIntoView?.({ block: "center", behavior: "smooth" });
    }, 0);
    return;
  }
  saveError.value = null;
  try {
    await settings.save({
      theme: theme.value,
      defaultStopTimeoutMs: defaultStopTimeoutMs.value,
      launchDaemonAtLogin: launchDaemonAtLogin.value,
      maxRunsPerCommand: maxRunsPerCommand.value,
      terminalBackgroundPath: terminalBackgroundPath.value,
      terminalBackgroundOpacity: terminalBackgroundOpacity.value,
      logRetention: {
        maxFileBytes: maxFileMib.value * MIB,
        maxTotalBytes: maxTotalMib.value * MIB,
        maxFilesPerCommand: maxFilesPerCommand.value,
      },
    });
    await loadInfo();
  } catch (caught) {
    saveError.value = toDaemonError(caught);
  }
}

/** Collects a redacted support report; environment values are never included. */
async function generateDiagnostics(): Promise<void> {
  copyState.value = "idle";
  await projects.ensureLoaded();
  for (const project of projects.items) {
    await commands.ensureLoaded(project.id);
    await runs.loadForProject(project.id);
  }
  await loadInfo();

  const report = buildDiagnostics({
    appVersion: __APP_VERSION__,
    platform: navigator.userAgent,
    status: connection.status,
    info: info.value,
    health: connection.health,
    settings: settings.settings,
    notifyChannelCount: channels.loaded ? channels.items.length : null,
    projects: projects.items,
    commands: projects.items.flatMap((project) => commands.list(project.id)),
    runs: Object.values(runs.byCommand).flat(),
  });
  diagnostics.value = formatDiagnostics(report);
}

function channelSaved(channel: NotifyChannel): void {
  const created = channelEditor.value === "new";
  channelEditor.value = null;
  ui.notify("success", created ? `已添加渠道「${channel.name}」` : "渠道已更新");
}

async function confirmChannelDelete(): Promise<void> {
  const channel = channelDeleting.value;
  if (channel === null) {
    return;
  }
  channelDeleteBusy.value = true;
  channelDeleteError.value = null;
  try {
    await channels.remove(channel.id);
    channelDeleting.value = null;
    ui.notify("success", `已删除渠道「${channel.name}」`);
  } catch (caught) {
    channelDeleteError.value = channelInUseMessage(toDaemonError(caught));
  } finally {
    channelDeleteBusy.value = false;
  }
}

function cancelChannelDelete(): void {
  channelDeleting.value = null;
  channelDeleteError.value = null;
}

async function copyDiagnostics(): Promise<void> {
  const payload = diagnostics.value;
  if (payload === null) {
    return;
  }
  // Falls back to execCommand when the async clipboard API is refused.
  if (await writeClipboard(payload)) {
    copyState.value = "copied";
    ui.notify("success", "诊断信息已复制到剪贴板");
  } else {
    copyState.value = "failed";
    ui.notify("info", "无法访问剪贴板，请手动选择文本复制");
  }
}

async function confirmShutdown(): Promise<void> {
  shuttingDown.value = true;
  try {
    await api.shutdownDaemon(false);
    ui.notify("info", "已请求关闭守护进程，所有受管进程会被有序停止");
    shutdownOpen.value = false;
  } catch (caught) {
    ui.reportError(toDaemonError(caught), "关闭守护进程失败");
  } finally {
    shuttingDown.value = false;
  }
}

watch(
  () => settings.settings,
  (next) => {
    if (next !== null) {
      apply(next);
    }
  },
  { immediate: true },
);

watch(
  () => connection.sessionEpoch,
  () => void loadInfo(),
);

onMounted(async () => {
  await Promise.all([settings.ensureLoaded(), channels.ensureLoaded()]);
  await loadInfo();
});
</script>

<template>
  <section class="view">
    <header class="view-header">
      <div>
        <h1>设置</h1>
        <p class="muted">所有可修改设置都由守护进程持久化</p>
      </div>
      <button
        type="button"
        class="button"
        :disabled="settings.loading"
        @click="settings.refresh()"
      >
        重新读取
      </button>
    </header>

    <ErrorNotice v-if="settings.error" :error="settings.error" @retry="settings.refresh()" />
    <LoadingState v-else-if="settings.loading && !settings.loaded" />

    <form v-else class="card panel" @submit.prevent="save">
      <div class="panel-title"><h2>偏好</h2></div>
      <div class="body">
        <div class="field">
          <label for="setting-theme">主题</label>
          <SelectMenu id="setting-theme" v-model="theme" :options="THEMES" />
          <p class="field-hint">当前生效：{{ ui.resolvedTheme === "dark" ? "深色" : "浅色" }}</p>
        </div>

        <div class="field">
          <label for="setting-stop-timeout">默认优雅停止超时（毫秒）</label>
          <input
            id="setting-stop-timeout"
            v-model.number="defaultStopTimeoutMs"
            class="input"
            type="number"
            :min="MIN_STOP_TIMEOUT_MS"
            :max="MAX_STOP_TIMEOUT_MS"
            step="100"
            :aria-invalid="errorFor('defaultStopTimeoutMs') !== null"
          />
          <p v-if="errorFor('defaultStopTimeoutMs')" id="setting-stop-timeout-error" class="field-error">
            {{ errorFor("defaultStopTimeoutMs") }}
          </p>
          <p v-else class="field-hint">新建命令时的默认值。</p>
        </div>

        <div class="field">
          <span class="field-label">开机/登录启动</span>
          <label class="checkbox">
            <input v-model="launchDaemonAtLogin" type="checkbox" />
            登录时启动守护进程
          </label>
          <p class="field-hint">
            注册的是控制台本身，它启动后会自己拉起守护进程。登录时只在托盘出现图标，不会弹出窗口，点托盘图标即可打开。
          </p>
        </div>

        <div class="field">
          <span class="field-label">终端背景图</span>
          <div class="background-row">
            <p class="mono path-preview">{{ terminalBackgroundPath ?? "未设置" }}</p>
            <button type="button" class="button" @click="pickBackground">选择图片</button>
            <button
              type="button"
              class="button"
              :disabled="terminalBackgroundPath === null"
              @click="terminalBackgroundPath = null"
            >
              清除
            </button>
          </div>
          <p class="field-hint">本机图片，用作 SSH 终端衬底。不经过云端。</p>
        </div>

        <div class="field">
          <label for="setting-bg-opacity">背景图可见度（%）</label>
          <input
            id="setting-bg-opacity"
            v-model.number="terminalBackgroundOpacity"
            class="input"
            type="number"
            min="0"
            max="100"
            :aria-invalid="errorFor('terminalBackgroundOpacity') !== null"
          />
          <p v-if="errorFor('terminalBackgroundOpacity')" class="field-error">
            {{ errorFor("terminalBackgroundOpacity") }}
          </p>
          <p v-else class="field-hint">数值越大，图片越清楚、终端底色越淡。</p>
        </div>
      </div>

      <div class="panel-title"><h2>日志与历史保留</h2></div>
      <div class="body">
        <div class="field">
          <label for="setting-max-file">单个日志文件上限（MiB）</label>
          <input
            id="setting-max-file"
            v-model.number="maxFileMib"
            class="input"
            type="number"
            min="1"
            max="512"
            :aria-invalid="errorFor('maxFileBytes') !== null"
          />
          <p v-if="errorFor('maxFileBytes')" id="setting-max-file-error" class="field-error">
            {{ errorFor("maxFileBytes") }}
          </p>
          <p v-else class="field-hint">
            {{ formatBytes(maxFileMib * MIB) }} 后滚动到新文件；正在运行的实例沿用它启动时的上限。
          </p>
        </div>

        <div class="field">
          <label for="setting-max-total">日志总量上限（MiB）</label>
          <input
            id="setting-max-total"
            v-model.number="maxTotalMib"
            class="input"
            type="number"
            min="1"
            max="65536"
            :aria-invalid="errorFor('maxTotalBytes') !== null"
          />
          <p v-if="errorFor('maxTotalBytes')" id="setting-max-total-error" class="field-error">
            {{ errorFor("maxTotalBytes") }}
          </p>
          <p v-else class="field-hint">超出后从最旧的段开始清理，保存时立即执行一次。</p>
        </div>

        <div class="field">
          <label for="setting-max-files">每条命令保留文件数</label>
          <input
            id="setting-max-files"
            v-model.number="maxFilesPerCommand"
            class="input"
            type="number"
            min="1"
            :max="MAX_FILES_PER_COMMAND"
            :aria-invalid="errorFor('maxFilesPerCommand') !== null"
          />
          <p v-if="errorFor('maxFilesPerCommand')" id="setting-max-files-error" class="field-error">
            {{ errorFor("maxFilesPerCommand") }}
          </p>
          <p v-else class="field-hint">保留策略在守护进程下次启动时应用到新的运行实例。</p>
        </div>

        <div class="field">
          <label for="setting-max-runs">每条命令保留运行记录数</label>
          <input
            id="setting-max-runs"
            v-model.number="maxRunsPerCommand"
            class="input"
            type="number"
            min="1"
            :max="MAX_RUNS_PER_COMMAND"
            :aria-invalid="errorFor('maxRunsPerCommand') !== null"
          />
          <p v-if="errorFor('maxRunsPerCommand')" id="setting-max-runs-error" class="field-error">
            {{ errorFor("maxRunsPerCommand") }}
          </p>
          <p v-else class="field-hint">
            超出后从最旧的已结束记录开始删除，连同它们的日志；运行中的实例不受影响。
          </p>
        </div>
      </div>

      <div class="actions">
        <p v-if="saveError && saveError.field === undefined" class="field-error" role="alert">
          {{ saveError.message }}
        </p>
        <span class="spacer"></span>
        <button
          type="submit"
          class="button button--primary"
          :disabled="settings.saving || !connection.isConnected"
        >
          {{ settings.saving ? "保存中…" : "保存设置" }}
        </button>
      </div>
    </form>

    <div class="card panel" aria-label="告警通知渠道">
      <div class="panel-title">
        <h2>告警通知渠道</h2>
        <button
          type="button"
          class="button"
          :disabled="!connection.isConnected || channelEditor !== null"
          @click="channelEditor = 'new'"
        >
          新增渠道
        </button>
      </div>
      <p class="field-hint panel-lead">
        每个渠道对应一个钉钉群机器人。开启某个进程的告警时，在进程详情里选择发到哪个渠道；不同进程可以选不同的群。
      </p>

      <ErrorNotice v-if="channels.error" :error="channels.error" @retry="channels.refresh()" />
      <LoadingState v-else-if="channels.loading && !channels.loaded" />
      <template v-else>
        <p v-if="channels.items.length === 0 && channelEditor === null" class="empty muted">
          还没有渠道。先新增一个，进程详情里才能开启告警。
        </p>
        <ul v-else-if="channels.items.length" class="channel-list">
          <li v-for="channel in channels.items" :key="channel.id" class="channel-row">
            <div class="channel-main">
              <strong class="channel-name">{{ channel.name }}</strong>
              <span class="mono muted channel-url" :title="maskWebhook(channel.webhookUrl)">
                {{ maskWebhook(channel.webhookUrl) }}
              </span>
              <span v-if="channel.secret" class="tag">已加签</span>
            </div>
            <div class="channel-actions">
              <button
                type="button"
                class="button button--small"
                :disabled="channelEditor !== null"
                @click="channelEditor = channel"
              >
                编辑
              </button>
              <button
                type="button"
                class="button button--small button--danger"
                :disabled="channelEditor !== null"
                @click="channelDeleting = channel"
              >
                删除
              </button>
            </div>
          </li>
        </ul>

        <NotifyChannelForm
          v-if="channelEditor !== null"
          class="channel-editor"
          :channel="channelEditor === 'new' ? null : channelEditor"
          @saved="channelSaved"
          @cancel="channelEditor = null"
        />
      </template>
    </div>

    <div class="card panel">
      <div class="panel-title">
        <h2>守护进程</h2>
        <span :class="`badge badge--${connection.stateVariant}`">
          <span class="badge-dot" aria-hidden="true"></span>
          {{ connection.stateLabel }}
        </span>
      </div>

      <ErrorNotice v-if="infoError" :error="infoError" @retry="loadInfo()" />
      <p v-else-if="info === null" class="body muted">
        守护进程不可用时无法读取诊断信息。
      </p>
      <dl v-else class="rows">
        <dt>健康状态</dt>
        <dd>{{ connection.health?.state ?? "未知" }}</dd>
        <dt>守护进程版本</dt>
        <dd>{{ info.daemonVersion }}</dd>
        <dt>协议版本</dt>
        <dd>v{{ info.protocolVersion }}</dd>
        <dt>进程 ID</dt>
        <dd>{{ info.pid }}</dd>
        <dt>启动时间</dt>
        <dd>{{ formatTimestamp(info.startedAt) }}</dd>
        <dt>运行时长</dt>
        <dd>{{ uptime }}</dd>
        <dt>数据库</dt>
        <dd class="mono path">{{ info.databasePath }}</dd>
        <dt>日志目录</dt>
        <dd class="mono path">{{ info.logDirectory }}</dd>
      </dl>

      <div class="actions">
        <button
          type="button"
          class="button"
          :disabled="!connection.isConnected"
          @click="generateDiagnostics"
        >
          生成诊断信息
        </button>
        <button
          v-if="diagnostics"
          type="button"
          class="button"
          @click="copyDiagnostics"
        >
          {{ copyState === "copied" ? "已复制" : "复制" }}
        </button>
        <span class="spacer"></span>
        <button
          type="button"
          class="button button--danger"
          :disabled="!connection.isConnected"
          @click="shutdownOpen = true"
        >
          关闭守护进程
        </button>
      </div>

      <div v-if="diagnostics" class="diagnostics">
        <p class="field-hint">
          报告不包含会话凭据，也不包含任何环境变量的值，仅列出变量名。
        </p>
        <textarea
          class="textarea mono report"
          readonly
          spellcheck="false"
          aria-label="诊断信息"
          :value="diagnostics"
        ></textarea>
      </div>
    </div>

    <ConfirmDialog
      :open="shutdownOpen"
      title="关闭守护进程"
      message="关闭后所有受管进程会被有序停止，界面将失去连接。"
      detail="下次打开应用时会自动重新启动守护进程。"
      confirm-label="关闭"
      danger
      :busy="shuttingDown"
      @cancel="shutdownOpen = false"
      @confirm="confirmShutdown"
    />

    <ConfirmDialog
      :open="channelDeleting !== null"
      title="删除通知渠道"
      :message="`确定删除「${channelDeleting?.name ?? ''}」？`"
      :detail="channelDeleteError ?? '还在用这个渠道的进程告警会阻止删除；先在进程详情里关掉它们。'"
      confirm-label="删除"
      danger
      :busy="channelDeleteBusy"
      @cancel="cancelChannelDelete"
      @confirm="confirmChannelDelete"
    />
  </section>
</template>

<style scoped>
.view {
  display: grid;
  gap: var(--space-3);
  align-content: start;
}

.view-header {
  display: flex;
  align-items: flex-start;
  justify-content: space-between;
  gap: var(--space-3);
}

.panel {
  overflow: hidden;
}

.body {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(240px, 1fr));
  gap: var(--space-3);
  padding: var(--space-3) var(--space-4);
}

.background-row {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--space-2);
}

.panel-lead {
  margin: 0;
  padding: var(--space-2) var(--space-4) 0;
}

.empty {
  margin: 0;
  padding: var(--space-3) var(--space-4) var(--space-4);
  font-size: 13px;
}

.channel-list {
  display: grid;
  gap: 2px;
  margin: 0;
  padding: var(--space-3) var(--space-3) var(--space-2);
  list-style: none;
}

.channel-row {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--space-3);
  padding: 8px var(--space-2);
  border-radius: var(--radius-sm);
}

.channel-row:hover {
  background: var(--surface-hover);
}

.channel-main {
  display: flex;
  flex-wrap: wrap;
  align-items: baseline;
  gap: 4px var(--space-2);
  min-width: 0;
}

.channel-name {
  font-size: 13px;
}

.channel-url {
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  font-size: 12px;
}

.tag {
  padding: 1px 6px;
  border-radius: var(--radius-sm);
  background: var(--state-done-soft);
  color: var(--state-done);
  font-size: 10px;
  font-weight: 700;
}

.channel-actions {
  display: flex;
  flex-shrink: 0;
  gap: var(--space-1);
}

.channel-editor {
  margin: 0 var(--space-4) var(--space-4);
}

.path-preview {
  flex: 1;
  min-width: 120px;
  margin: 0;
  font-size: 12px;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.rows {
  display: grid;
  grid-template-columns: 140px minmax(0, 1fr);
  gap: var(--space-2) var(--space-3);
  margin: 0;
  padding: var(--space-3) var(--space-4);
  font-size: 13px;
}

.rows dt {
  color: var(--text-muted);
}

.rows dd {
  margin: 0;
}

.path {
  overflow-wrap: anywhere;
}

.actions {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--space-2);
  padding: var(--space-3) var(--space-4) var(--space-4);
}

.diagnostics {
  display: grid;
  gap: var(--space-2);
  padding: 0 var(--space-4) var(--space-4);
}

.report {
  min-height: 220px;
  font-size: 11px;
  line-height: 1.5;
  white-space: pre;
}
</style>
