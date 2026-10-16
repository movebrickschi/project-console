<script setup lang="ts">
import { writeClipboard } from "../utils/clipboard";
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from "vue";

import { isConflict, toDaemonError } from "../api/errors";
import type { Command, CommandId, Project } from "../api/generated";
import { openExternalUrl } from "../api/opener";
import { useNow } from "../composables/useNow";
import { useCommandsStore } from "../stores/commands";
import { useConnectionStore } from "../stores/connection";
import { useRunsStore } from "../stores/runs";
import { useServiceUrlsStore } from "../stores/serviceUrls";
import { useSettingsStore } from "../stores/settings";
import { useUiStore } from "../stores/ui";
import { formatDuration, isSensitiveKey } from "../utils/format";
import CommandFormDialog from "./CommandFormDialog.vue";
import ConfirmDialog from "./ConfirmDialog.vue";
import EmptyState from "./EmptyState.vue";
import LoadingState from "./LoadingState.vue";
import RunStateBadge from "./RunStateBadge.vue";

/** How long a command arrived at from its log stays marked. */
const REVEAL_MARK_MS = 2400;

const props = defineProps<{ project: Project; focusCommandId?: CommandId | null }>();
const emit = defineEmits<{ inspect: [Command] }>();

const commands = useCommandsStore();
const runs = useRunsStore();
const serviceUrls = useServiceUrlsStore();
const settings = useSettingsStore();
const connection = useConnectionStore();
const ui = useUiStore();
const now = useNow();

const formOpen = ref(false);
const editing = ref<Command | null>(null);
const pendingDelete = ref<Command | null>(null);
const pendingStop = ref<{ command: Command; force: boolean } | null>(null);
const stopAllOpen = ref(false);
const bulk = ref<"start" | "stop" | null>(null);
const busy = ref(false);

const items = computed(() => commands.list(props.project.id));
const defaultStopTimeoutMs = computed(() => settings.settings?.defaultStopTimeoutMs ?? 10_000);
const canOperate = computed(() => connection.isConnected && !props.project.archived);
const startable = computed(() => items.value.filter((command) => activeRun(command) === null));
const stoppable = computed(() => items.value.filter((command) => activeRun(command) !== null));

function activeRun(command: Command) {
  return runs.active(command.id);
}

/** The daemon answers a start in milliseconds, but the work it kicks off is
 * silent now that managed processes get no console window of their own. */
function awaiting(command: Command, action: "start" | "restart"): boolean {
  return runs.pendingAction(command.id) === action;
}

function uptime(command: Command): string | null {
  const run = activeRun(command);
  if (run === null || run.state === "starting") {
    return null;
  }
  const started = new Date(run.startedAt).getTime();
  if (Number.isNaN(started)) {
    return null;
  }
  return formatDuration(Math.max(0, now.value - started));
}

async function openLink(url: string): Promise<void> {
  try {
    await openExternalUrl(url);
  } catch (caught) {
    ui.reportError(toDaemonError(caught), "打开链接失败");
  }
}

async function copyLink(url: string): Promise<void> {
  if (await writeClipboard(url)) {
    ui.notify("success", "地址已复制");
  } else {
    // Clipboard access can be denied; the address stays selectable on screen.
    ui.notify("error", "复制失败，请手动选中地址");
  }
}

/** Environment values are never rendered, only their names. */
function envSummary(command: Command): string {
  const keys = Object.keys(command.env);
  if (keys.length === 0) {
    return "";
  }
  return keys
    .map((key) => (isSensitiveKey(key) ? `${key}=••••` : key))
    .join(" ");
}

function openCreate(): void {
  editing.value = null;
  formOpen.value = true;
}

function openEdit(command: Command): void {
  editing.value = command;
  formOpen.value = true;
}

async function guard(action: () => Promise<unknown>, context: string): Promise<void> {
  try {
    await action();
  } catch (caught) {
    const failure = toDaemonError(caught);
    ui.reportError(failure, context);
  }
}

async function start(command: Command): Promise<void> {
  await guard(() => runs.start(command.id), "启动失败");
}

async function restart(command: Command): Promise<void> {
  await guard(() => runs.restart(command.id), "重启失败");
}

/**
 * Walks the commands one at a time, in the order the user arranged them.
 *
 * Services in a project routinely depend on each other, and firing every spawn
 * at once would both scramble that order and stampede the machine. One failure
 * does not stop the sweep; the summary names everything that did not make it.
 */
async function sweep(
  targets: Command[],
  action: (command: Command) => Promise<unknown>,
  label: string,
): Promise<void> {
  const failures: string[] = [];
  for (const command of targets) {
    try {
      await action(command);
    } catch {
      failures.push(command.name);
    }
  }
  if (failures.length === 0) {
    ui.notify("success", `已${label} ${targets.length} 条命令`);
    return;
  }
  ui.notify(
    "error",
    `${failures.length}/${targets.length} 条命令${label}失败`,
    failures.join("、"),
  );
}

async function startAll(): Promise<void> {
  const targets = startable.value;
  if (targets.length === 0 || bulk.value !== null) {
    return;
  }
  bulk.value = "start";
  try {
    runs.beginOutcomeBatch();
    try {
      await sweep(targets, (command) => runs.start(command.id), "启动");
    } finally {
      runs.sealOutcomeBatch();
    }
  } finally {
    bulk.value = null;
  }
}

async function confirmStopAll(): Promise<void> {
  const targets = stoppable.value;
  if (targets.length === 0 || bulk.value !== null) {
    stopAllOpen.value = false;
    return;
  }
  bulk.value = "stop";
  busy.value = true;
  try {
    await sweep(
      targets,
      (command) => {
        const run = activeRun(command);
        return run === null ? Promise.resolve() : runs.stop(command.id, run.id, false);
      },
      "停止",
    );
  } finally {
    bulk.value = null;
    busy.value = false;
    stopAllOpen.value = false;
  }
}

async function confirmStop(): Promise<void> {
  const request = pendingStop.value;
  if (request === null) {
    return;
  }
  const run = activeRun(request.command);
  if (run === null) {
    pendingStop.value = null;
    return;
  }
  busy.value = true;
  await guard(() => runs.stop(request.command.id, run.id, request.force), "停止失败");
  busy.value = false;
  pendingStop.value = null;
}

async function confirmDelete(): Promise<void> {
  const command = pendingDelete.value;
  if (command === null) {
    return;
  }
  busy.value = true;
  try {
    await commands.remove(props.project.id, command.id);
    pendingDelete.value = null;
  } catch (caught) {
    const failure = toDaemonError(caught);
    ui.reportError(
      failure,
      isConflict(failure) ? "删除被拒绝：请先停止运行实例" : "删除失败",
    );
  } finally {
    busy.value = false;
  }
}

/** The panel owns the data it renders so it can be reused on any view. */
async function load(): Promise<void> {
  await settings.ensureLoaded();
  await commands.ensureLoaded(props.project.id);
  await runs.loadForProject(props.project.id);
}

/** A failed read leaves the project unloaded; without this the panel would
 * claim the project has no commands. */
async function retryLoad(): Promise<void> {
  await commands.load(props.project.id);
  await runs.loadForProject(props.project.id);
}

const rowNodes = new Map<CommandId, HTMLElement>();
const marked = ref<CommandId | null>(null);
let markTimer = 0;

function registerRow(commandId: CommandId, element: unknown): void {
  if (element instanceof HTMLElement) {
    rowNodes.set(commandId, element);
  } else {
    rowNodes.delete(commandId);
  }
}

/**
 * Brings the command a log linked back to into view and marks it.
 *
 * The mark is temporary because it only answers "which one did I come from".
 * Left on it would read as a selection, which the row does not otherwise have,
 * and the query stays in the URL long after that question is settled.
 */
async function reveal(): Promise<void> {
  const commandId = props.focusCommandId ?? null;
  if (commandId === null) {
    return;
  }
  // The rows render from the store, so the node may not exist on the tick the
  // prop arrives — first paint of a fresh navigation is the usual case.
  await nextTick();
  const row = rowNodes.get(commandId);
  if (row === undefined) {
    return;
  }
  const smooth = !window.matchMedia("(prefers-reduced-motion: reduce)").matches;
  row.scrollIntoView({ block: "center", behavior: smooth ? "smooth" : "auto" });
  marked.value = commandId;
  window.clearTimeout(markTimer);
  markTimer = window.setTimeout(() => {
    marked.value = null;
  }, REVEAL_MARK_MS);
}

onMounted(() => void load().then(reveal));
watch(() => props.project.id, () => void load().then(reveal));
watch(() => props.focusCommandId, () => void reveal());

onBeforeUnmount(() => window.clearTimeout(markTimer));

async function move(command: Command, offset: number): Promise<void> {
  const order = items.value.map((item) => item.id);
  const index = order.indexOf(command.id);
  const target = index + offset;
  if (index < 0 || target < 0 || target >= order.length) {
    return;
  }
  const next = [...order];
  const moved = next[index];
  const replaced = next[target];
  if (moved === undefined || replaced === undefined) {
    return;
  }
  next[index] = replaced;
  next[target] = moved;
  await guard(() => commands.reorder(props.project.id, next), "调整顺序失败");
}
</script>

<template>
  <section class="card panel">
    <div class="panel-title">
      <h2>命令与运行控制</h2>
      <div class="row">
        <span class="muted">{{ items.length }} 条</span>
        <template v-if="items.length > 1">
          <button
            type="button"
            class="button button--small"
            :disabled="!canOperate || bulk !== null || startable.length === 0"
            :title="`按当前顺序依次启动 ${startable.length} 条未运行的命令`"
            @click="startAll"
          >
            {{ bulk === "start" ? "启动中…" : "全部启动" }}
          </button>
          <button
            type="button"
            class="button button--small"
            :disabled="!connection.isConnected || bulk !== null || stoppable.length === 0"
            :title="`停止 ${stoppable.length} 个运行中的实例`"
            @click="stopAllOpen = true"
          >
            {{ bulk === "stop" ? "停止中…" : "全部停止" }}
          </button>
        </template>
        <button
          type="button"
          class="button button--small button--primary"
          :disabled="project.archived"
          :title="project.archived ? '已归档项目不能新增命令' : undefined"
          @click="openCreate"
        >
          新增命令
        </button>
      </div>
    </div>

    <LoadingState v-if="commands.isLoading(project.id)" />
    <EmptyState
      v-else-if="commands.byProject[project.id] === undefined && commands.error !== null"
      title="命令加载失败"
      :description="commands.error.message"
    >
      <button type="button" class="button" @click="retryLoad">重试</button>
    </EmptyState>
    <EmptyState
      v-else-if="items.length === 0"
      title="还没有命令"
      description="添加命令后即可启动、停止和查看日志。"
    >
      <button
        type="button"
        class="button"
        :disabled="project.archived"
        @click="openCreate"
      >
        新增命令
      </button>
    </EmptyState>

    <TransitionGroup v-else tag="ul" name="row" class="list">
      <li
        v-for="(command, index) in items"
        :key="command.id"
        :ref="(element) => registerRow(command.id, element)"
        class="item"
        :class="{ 'item--marked': marked === command.id }"
      >
        <div class="item-head">
          <button
            type="button"
            class="item-name truncate"
            :title="command.name"
            :aria-label="`查看 ${command.name} 的日志`"
            @click="emit('inspect', command)"
          >
            {{ command.name }}
          </button>
          <RunStateBadge
            :run="runs.latest(command.id)"
            inspectable
            @inspect="emit('inspect', command)"
          />
          <span v-if="uptime(command)" class="muted duration">{{ uptime(command) }}</span>
          <span v-if="command.autostart" class="tag">自动启动</span>
          <span v-if="command.restartPolicy !== 'never'" class="tag">
            重启：{{ command.restartPolicy === "always" ? "总是" : "失败时" }}
          </span>
          <span v-if="command.executionMode === 'shell'" class="tag tag--warn">shell</span>
          <span class="spacer"></span>

          <div class="row controls">
            <button
              type="button"
              class="button button--small"
              :disabled="!canOperate || runs.isPending(command.id) || activeRun(command) !== null"
              :title="activeRun(command) !== null ? '该命令已有活动运行实例' : undefined"
              @click="start(command)"
            >
              <span v-if="awaiting(command, 'start')" class="button-spinner" aria-hidden="true"></span>
              {{ awaiting(command, "start") ? "启动中" : "启动" }}
            </button>
            <button
              type="button"
              class="button button--small"
              :disabled="!connection.isConnected || runs.isPending(command.id) || activeRun(command) === null"
              @click="pendingStop = { command, force: false }"
            >
              停止
            </button>
            <button
              type="button"
              class="button button--small"
              :disabled="!canOperate || runs.isPending(command.id)"
              @click="restart(command)"
            >
              <span v-if="awaiting(command, 'restart')" class="button-spinner" aria-hidden="true"></span>
              {{ awaiting(command, "restart") ? "重启中" : "重启" }}
            </button>
            <button
              v-if="activeRun(command) !== null"
              type="button"
              class="button button--small"
              :aria-label="`查看 ${command.name} 的日志`"
              @click="emit('inspect', command)"
            >
              查看日志
            </button>
          </div>

          <div class="row controls">
            <button
              type="button"
              class="button button--icon"
              :aria-label="`上移 ${command.name}`"
              :disabled="index === 0 || !connection.isConnected"
              @click="move(command, -1)"
            >
              ↑
            </button>
            <button
              type="button"
              class="button button--icon"
              :aria-label="`下移 ${command.name}`"
              :disabled="index === items.length - 1 || !connection.isConnected"
              @click="move(command, 1)"
            >
              ↓
            </button>
            <button
              type="button"
              class="button button--small"
              :disabled="!connection.isConnected"
              @click="openEdit(command)"
            >
              编辑
            </button>
            <button
              type="button"
              class="button button--small button--danger"
              :disabled="!connection.isConnected || activeRun(command) !== null"
              :title="activeRun(command) !== null ? '请先停止运行实例再删除' : undefined"
              @click="pendingDelete = command"
            >
              删除
            </button>
          </div>
        </div>

        <p
          class="muted mono command-line truncate"
          :title="`${command.program} ${command.args.join(' ')}`"
        >
          {{ command.program }} {{ command.args.join(" ") }}
        </p>
        <p class="muted meta">
          <span v-if="command.cwd">工作目录 {{ command.cwd }}</span>
          <span v-else>工作目录 {{ project.rootPath }}</span>
          <span>停止超时 {{ command.stopTimeoutMs }} ms</span>
          <span v-if="envSummary(command)">环境 {{ envSummary(command) }}</span>
        </p>
        <p
          v-if="activeRun(command)?.pid"
          class="muted meta"
        >
          <span>PID {{ activeRun(command)?.pid }}</span>
          <span v-if="(activeRun(command)?.restartAttempt ?? 0) > 0">
            已重启 {{ activeRun(command)?.restartAttempt }} 次
          </span>
        </p>
        <p v-if="serviceUrls.urls(command.id).length > 0" class="muted meta links">
          <span>访问地址</span>
          <span v-for="url in serviceUrls.urls(command.id)" :key="url" class="link-chip">
            <button
              type="button"
              class="link"
              :title="`在浏览器中打开 ${url}`"
              @click="openLink(url)"
            >
              {{ url }}
            </button>
            <button
              type="button"
              class="button button--icon"
              :aria-label="`复制 ${url}`"
              @click="copyLink(url)"
            >
              ⧉
            </button>
          </span>
        </p>
      </li>
    </TransitionGroup>

    <CommandFormDialog
      :open="formOpen"
      :project-id="project.id"
      :project-root="project.rootPath"
      :command="editing"
      :default-stop-timeout-ms="defaultStopTimeoutMs"
      @close="formOpen = false"
    />

    <ConfirmDialog
      v-if="pendingStop"
      :open="true"
      title="停止运行实例"
      :message="`停止「${pendingStop.command.name}」会终止其整棵进程树。`"
      detail="超时后守护进程会强制终止剩余后代进程。"
      confirm-label="停止"
      :busy="busy"
      danger
      @cancel="pendingStop = null"
      @confirm="confirmStop"
    />

    <ConfirmDialog
      v-if="stopAllOpen"
      :open="true"
      title="停止全部运行实例"
      :message="`将依次停止 ${stoppable.length} 个运行中的实例，每个都会终止其整棵进程树。`"
      detail="超时后守护进程会强制终止剩余后代进程。"
      confirm-label="全部停止"
      :busy="busy"
      danger
      @cancel="stopAllOpen = false"
      @confirm="confirmStopAll"
    />

    <ConfirmDialog
      v-if="pendingDelete"
      :open="true"
      title="删除命令"
      :message="`删除「${pendingDelete.name}」会同时移除它的运行历史。`"
      confirm-label="删除"
      :busy="busy"
      danger
      @cancel="pendingDelete = null"
      @confirm="confirmDelete"
    />
  </section>
</template>

<style scoped>
.panel {
  overflow: hidden;
}

.list {
  display: grid;
  margin: 0;
  padding: 0;
  list-style: none;
}

.item {
  display: grid;
  gap: 2px;
  padding: var(--space-3) var(--space-4);
  border-bottom: 1px solid var(--line-soft);
  /* Slower than the token: this one is watched fading out rather than answering
     a pointer, and at 120ms the mark reads as a flicker. */
  transition: background 480ms ease;
}

.item:last-child {
  border-bottom: none;
}

/* The command a log view came back to, held just long enough to be found in a
   list that can run well past a screen. */
.item--marked {
  background: var(--accent-soft);
}

.item-head {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--space-2);
}

.item-name {
  padding: 0;
  border: none;
  background: none;
  color: var(--text-strong);
  font-size: 14px;
  font-weight: 650;
  cursor: pointer;
  transition: color var(--transition);
}

.item-name:hover {
  color: var(--accent);
}

/* Reordering is the one edit here with no dialog and no confirmation: the row
   sliding to its new place is the whole feedback that the click landed. */
.row-move {
  transition: transform var(--duration-3) var(--ease-out);
}

.row-enter-active {
  transition:
    opacity var(--duration-2) var(--ease-out),
    transform var(--duration-2) var(--ease-out);
}

.row-enter-from {
  opacity: 0;
  transform: translateY(-6px);
}

.controls {
  flex: none;
}

.duration {
  font-size: 12px;
  font-variant-numeric: tabular-nums;
}

.command-line {
  font-size: 12px;
}

.meta {
  display: flex;
  flex-wrap: wrap;
  gap: var(--space-1) var(--space-3);
  font-size: 12px;
}

.links {
  align-items: center;
}

.link-chip {
  display: inline-flex;
  align-items: center;
  gap: var(--space-1);
}

.link {
  padding: 0;
  border: none;
  background: none;
  color: var(--accent);
  font: inherit;
  font-family: var(--font-mono);
  cursor: pointer;
  transition: color var(--transition);
}

.link:hover {
  color: var(--accent-hover);
  text-decoration: underline;
}
</style>
