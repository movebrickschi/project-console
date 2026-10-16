<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch } from "vue";
import { hasOpenPopup, useDialogFocus } from "../composables/dialogFocus";

import { pickDirectory, pickExecutable } from "../api/dialog";
import { toDaemonError, type DaemonError } from "../api/errors";
import type {
  Command,
  DetectedCommand,
  DetectedCommandSource,
  ExecutionMode,
  ProjectId,
  RestartPolicy,
} from "../api/generated";
import { useCommandsStore } from "../stores/commands";
import {
  formatCommandLine,
  formatShellCommandLine,
  isExactlyOneLine,
  looksLikeShellScript,
  parseCommandLine,
} from "../utils/commandLine";
import ArgsEditor from "./ArgsEditor.vue";
import EnvEditor from "./EnvEditor.vue";
import SelectMenu from "./SelectMenu.vue";
import type { EnvEntry } from "./types";

const MAX_NAME_CHARS = 100;
const MAX_PROGRAM_CHARS = 2_048;
const MAX_ARGS = 256;
const MAX_ENV_VARS = 128;
/** Doubles as the step base of the timeout input, so it must stay a multiple of
 * that input's step: an unaligned minimum makes the spinner land on 10001. */
const MIN_STOP_TIMEOUT_MS = 100;
const MAX_STOP_TIMEOUT_MS = 300_000;

const props = defineProps<{
  open: boolean;
  projectId: ProjectId;
  projectRoot: string;
  command: Command | null;
  defaultStopTimeoutMs: number;
}>();

const emit = defineEmits<{ close: []; saved: [Command] }>();

const commands = useCommandsStore();

const name = ref("");
const program = ref("");
const args = ref<string[]>([]);
const cwd = ref("");
const env = ref<EnvEntry[]>([]);
const executionMode = ref<ExecutionMode>("direct");
const autostart = ref(false);
const restartPolicy = ref<RestartPolicy>("never");
const stopTimeoutMs = ref(10_000);
const submitting = ref(false);
const touched = ref(false);
const failure = ref<DaemonError | null>(null);

const RESTART_POLICIES: { value: RestartPolicy; label: string; hint: string }[] = [
  { value: "never", label: "从不", hint: "退出后保持停止状态" },
  { value: "on-failure", label: "失败时", hint: "非零退出码时按退避重启" },
  { value: "always", label: "总是", hint: "任何退出都重启，仍受频率上限约束" },
];

const EXECUTION_MODES: { value: ExecutionMode; label: string; hint: string }[] = [
  {
    value: "direct",
    label: "直接执行",
    hint: "推荐。参数按下面拆好的样子原样传给程序。",
  },
  {
    value: "shell",
    label: "通过 shell 执行",
    hint: "整行作为脚本交给系统 shell。管道、&& 与重定向按你写的生效。请只在信任该命令时使用。",
  },
];

/** Shown when the project itself has nothing to suggest. */
const STARTER_COMMAND_LINES = [
  "pnpm run dev",
  "npm run dev",
  "cargo run",
  "python -m http.server 8000",
];

const SOURCE_LABELS: Record<DetectedCommandSource, string> = {
  "package-json": "package.json",
  "cargo-toml": "Cargo.toml",
};

interface QuickFill {
  key: string;
  label: string;
  source: string | null;
  detail: string;
  commandLine: string;
  name: string | null;
}

const commandLine = ref("");
/**
 * The command line and the structured fields are two views of one value, so
 * each rewrites the other. This stops that from fighting the operator's cursor:
 * while the line is being typed it is the source of truth, and it is only
 * re-rendered from the structured fields once focus leaves.
 */
const commandLineFocused = ref(false);
const advancedOpen = ref(false);
const detected = ref<DetectedCommand[]>([]);
const detecting = ref(false);

const isEdit = computed(() => props.command !== null);
const title = computed(() => (isEdit.value ? "编辑命令" : "新增命令"));

/** The program and arguments exactly as `submit` would send them. */
const effective = computed(() => ({
  program: program.value.trim(),
  args: args.value.filter((argument) => argument !== ""),
}));

const commandLineIsExact = computed(() =>
  executionMode.value === "shell"
    ? true
    : isExactlyOneLine(effective.value.program, effective.value.args),
);

const shellScriptPreview = computed(() =>
  formatShellCommandLine(effective.value.program, effective.value.args),
);

const needsShellMode = computed(
  () => executionMode.value === "direct" && looksLikeShellScript(commandLine.value),
);

const quickFills = computed<QuickFill[]>(() => {
  if (detected.value.length > 0) {
    return detected.value.map((command, index) => ({
      key: `${command.source}-${index}-${command.name}`,
      label: command.name,
      source: SOURCE_LABELS[command.source],
      detail: command.detail === "" ? formatCommandLine(command.program, command.args) : command.detail,
      commandLine: formatCommandLine(command.program, command.args),
      name: command.name,
    }));
  }
  return STARTER_COMMAND_LINES.map((line) => ({
    key: line,
    label: line,
    source: null,
    detail: "",
    commandLine: line,
    name: null,
  }));
});

function applyCommandLine(value: string): void {
  commandLine.value = value;
  if (executionMode.value === "shell") {
    // Shell mode's one-line field is the script. Splitting it would turn
    // `&&` into a quoted argument and hand it to the first program.
    program.value = value;
    args.value = [];
    return;
  }
  const parsed = parseCommandLine(value);
  program.value = parsed.program;
  args.value = parsed.args;
}

function syncCommandLine(): void {
  if (commandLineFocused.value) {
    return;
  }
  commandLine.value =
    executionMode.value === "shell"
      ? formatShellCommandLine(effective.value.program, effective.value.args)
      : formatCommandLine(effective.value.program, effective.value.args);
}

function onExecutionModeSelect(next: string): void {
  executionMode.value = next as ExecutionMode;
  onExecutionModeChange();
}

function onExecutionModeChange(): void {
  if (executionMode.value === "shell") {
    const line =
      args.value.filter((argument) => argument !== "").length === 0
        ? program.value
        : formatCommandLine(effective.value.program, effective.value.args);
    program.value = line;
    args.value = [];
    commandLine.value = line;
    return;
  }
  applyCommandLine(commandLine.value);
}

watch([program, args], syncCommandLine, { deep: true });

function applyQuickFill(fill: QuickFill): void {
  applyCommandLine(fill.commandLine);
  syncCommandLine();
  if (fill.name !== null && name.value.trim() === "") {
    name.value = fill.name;
  }
}

/**
 * Suggestions are a convenience, so a project with no manifest — or one that
 * cannot be read — simply offers the generic starters instead of an error.
 */
async function loadDetected(): Promise<void> {
  detected.value = [];
  if (!props.open || props.command !== null) {
    return;
  }
  detecting.value = true;
  try {
    detected.value = await commands.detect(props.projectId);
  } catch {
    detected.value = [];
  } finally {
    detecting.value = false;
  }
}

const localErrors = computed(() => {
  const errors: Record<string, string> = {};
  if (name.value.trim() === "") {
    errors["name"] = "请填写命令名称";
  } else if (name.value.trim().length > MAX_NAME_CHARS) {
    errors["name"] = `名称最多 ${MAX_NAME_CHARS} 个字符`;
  }
  if (program.value.trim() === "") {
    errors["program"] = "请填写要执行的命令";
  } else if (program.value.trim().length > MAX_PROGRAM_CHARS) {
    errors["program"] = `程序路径最多 ${MAX_PROGRAM_CHARS} 个字符`;
  }
  if (args.value.length > MAX_ARGS) {
    errors["args"] = `参数最多 ${MAX_ARGS} 个`;
  }
  const keys = env.value.map((entry) => entry.key.trim()).filter((key) => key !== "");
  if (new Set(keys.map((key) => key.toLocaleLowerCase())).size !== keys.length) {
    errors["env"] = "变量名不能重复（忽略大小写）";
  }
  if (env.value.some((entry) => entry.key.trim() === "" && entry.value !== "")) {
    errors["env"] = "变量名不能为空";
  }
  if (env.value.length > MAX_ENV_VARS) {
    errors["env"] = `环境变量最多 ${MAX_ENV_VARS} 个`;
  }
  if (
    !Number.isInteger(stopTimeoutMs.value) ||
    stopTimeoutMs.value < MIN_STOP_TIMEOUT_MS ||
    stopTimeoutMs.value > MAX_STOP_TIMEOUT_MS
  ) {
    errors["stopTimeoutMs"] =
      `停止超时需在 ${MIN_STOP_TIMEOUT_MS} 到 ${MAX_STOP_TIMEOUT_MS} 毫秒之间`;
  }
  return errors;
});

const isValid = computed(() => Object.keys(localErrors.value).length === 0);

function errorFor(field: string): string | null {
  if (touched.value && localErrors.value[field] !== undefined) {
    return localErrors.value[field] ?? null;
  }
  if (failure.value?.field === field) {
    return failure.value.message;
  }
  return null;
}

const generalError = computed(() => {
  const error = failure.value;
  if (error === null) {
    return null;
  }
  const known = ["name", "program", "args", "env", "cwd", "stopTimeoutMs"];
  return error.field !== undefined && known.includes(error.field) ? null : error.message;
});

function reset(): void {
  const command = props.command;
  name.value = command?.name ?? "";
  program.value = command?.program ?? "";
  args.value = command === null ? [] : [...command.args];
  cwd.value = command?.cwd ?? "";
  env.value =
    command === null
      ? []
      : Object.entries(command.env).map(([key, value]) => ({ key, value }));
  executionMode.value = command?.executionMode ?? "direct";
  autostart.value = command?.autostart ?? false;
  restartPolicy.value = command?.restartPolicy ?? "never";
  stopTimeoutMs.value =
    command?.stopTimeoutMs ??
    Math.min(Math.max(props.defaultStopTimeoutMs, MIN_STOP_TIMEOUT_MS), MAX_STOP_TIMEOUT_MS);
  submitting.value = false;
  touched.value = false;
  failure.value = null;
  commandLineFocused.value = false;
  syncCommandLine();
  // A command the one-line view cannot carry has to open on the editor that can.
  advancedOpen.value = !commandLineIsExact.value;
  void loadDetected();
}

/* Only on the way in. Closing fades the panel out over its own beat, and
   resetting there would blank the fields the user is still watching leave. */
watch(
  () => [props.open, props.command],
  () => {
    if (props.open) {
      reset();
      window.setTimeout(() => {
        document.getElementById("command-name")?.focus();
      }, 0);
    }
  },
  { immediate: true },
);

const FOCUSABLE_SELECTOR =
  'button:not([disabled]), [href], input:not([disabled]), select:not([disabled]), textarea:not([disabled]), [tabindex]:not([tabindex="-1"])';

function focusablesIn(root: HTMLElement | null): HTMLElement[] {
  if (root === null) {
    return [];
  }
  return [...root.querySelectorAll<HTMLElement>(FOCUSABLE_SELECTOR)].filter(
    (el) => !el.hasAttribute("disabled") && el.tabIndex !== -1,
  );
}

const dialogRoot = ref<HTMLFormElement | null>(null);

function requestClose(): void {
  if (submitting.value) {
    return;
  }
  emit("close");
}

function onKeydown(event: KeyboardEvent): void {
  if (!props.open) {
    return;
  }
  if (event.key === "Escape") {
    // An open SelectMenu takes this Esc; the dialog closes on the next one.
    if (hasOpenPopup(dialogRoot.value)) {
      return;
    }
    event.preventDefault();
    event.stopPropagation();
    if (!submitting.value) {
      requestClose();
    }
    return;
  }
  if (submitting.value || event.key !== "Tab") {
    return;
  }
  const items = focusablesIn(dialogRoot.value);
  if (items.length === 0) {
    return;
  }
  const first = items[0];
  const last = items[items.length - 1];
  const active = document.activeElement;
  if (event.shiftKey) {
    if (active === first || (active instanceof Node && !dialogRoot.value?.contains(active))) {
      event.preventDefault();
      last?.focus();
    }
  } else if (active === last || (active instanceof Node && !dialogRoot.value?.contains(active))) {
    event.preventDefault();
    first?.focus();
  }
}

onMounted(() => document.addEventListener("keydown", onKeydown, true));
onBeforeUnmount(() => document.removeEventListener("keydown", onKeydown, true));

async function browseCwd(): Promise<void> {
  const selected = await pickDirectory(cwd.value === "" ? props.projectRoot : cwd.value);
  if (selected !== null) {
    cwd.value = selected;
  }
}

async function browseProgram(): Promise<void> {
  const selected = await pickExecutable(props.projectRoot);
  if (selected !== null) {
    program.value = selected;
  }
}

async function submit(): Promise<void> {
  touched.value = true;
  if (!isValid.value || submitting.value) {
    return;
  }
  submitting.value = true;
  failure.value = null;

  const payload = {
    name: name.value.trim(),
    program: program.value.trim(),
    args: args.value.map((argument) => argument).filter((argument) => argument !== ""),
    cwd: cwd.value.trim() === "" ? null : cwd.value.trim(),
    env: Object.fromEntries(
      env.value
        .filter((entry) => entry.key.trim() !== "")
        .map((entry) => [entry.key.trim(), entry.value]),
    ),
    executionMode: executionMode.value,
    autostart: autostart.value,
    restartPolicy: restartPolicy.value,
    stopTimeoutMs: stopTimeoutMs.value,
  };

  try {
    const command =
      props.command === null
        ? await commands.create({ projectId: props.projectId, ...payload })
        : await commands.update({ commandId: props.command.id, ...payload });
    emit("saved", command);
    emit("close");
  } catch (caught) {
    failure.value = toDaemonError(caught);
  } finally {
    submitting.value = false;
  }
}

// This dialog focuses its own field and traps Tab; also hand focus back to
// the control that opened it.
useDialogFocus({ isOpen: () => props.open, root: dialogRoot, trap: false, initialFocus: false });
</script>

<template>
  <Transition name="dialog">
    <div v-if="open" class="overlay" @click.self="requestClose">
      <form
        ref="dialogRoot"
        class="dialog card"
        role="dialog"
        aria-modal="true"
        :aria-label="title"
        @submit.prevent="submit"
      >
        <h2>{{ title }}</h2>

        <div v-if="!isEdit" class="field">
          <span class="field-label">快速填充</span>
          <p v-if="detecting" class="field-hint">正在读取项目清单…</p>
          <div v-else class="chips">
            <button
              v-for="fill in quickFills"
              :key="fill.key"
              type="button"
              class="chip"
              :title="fill.detail"
              @click="applyQuickFill(fill)"
            >
              <span class="chip__label">{{ fill.label }}</span>
              <span v-if="fill.source !== null" class="chip__source">{{ fill.source }}</span>
            </button>
          </div>
          <p class="field-hint">
            {{
              detected.length > 0
                ? "从项目根目录的清单里读到的命令，点一下就填好。"
                : "项目里没找到可读的清单，这些是常见的起点。"
            }}
          </p>
        </div>

        <div class="field">
          <label for="command-name">名称</label>
          <input
            id="command-name"
            v-model="name"
            class="input"
            type="text"
            :maxlength="MAX_NAME_CHARS"
            :aria-invalid="errorFor('name') !== null"
          />
          <p v-if="errorFor('name')" id="command-name-error" class="field-error">
            {{ errorFor("name") }}
          </p>
        </div>

        <div class="field">
          <label for="command-line">命令行</label>
          <input
            id="command-line"
            class="input mono"
            type="text"
            spellcheck="false"
            :placeholder="executionMode === 'shell' ? 'npm install && npm run dev:sit' : 'pnpm run dev'"
            :value="commandLine"
            :aria-invalid="errorFor('program') !== null"
            @input="applyCommandLine(($event.target as HTMLInputElement).value)"
            @focus="commandLineFocused = true"
            @blur="
              commandLineFocused = false;
              syncCommandLine();
            "
          />
          <p v-if="errorFor('program')" id="command-program-error" class="field-error">
            {{ errorFor("program") }}
          </p>
          <p v-else-if="needsShellMode" class="field-error">
            检测到 <code>&&</code> 或管道。直接执行会把它们当成参数交给第一个程序，不会串行。请改成「通过
            shell 执行」。
          </p>
          <p v-else-if="executionMode === 'shell'" class="field-hint">
            整行作为脚本交给系统 shell，<code>&&</code>、管道和重定向按你写的生效。
          </p>
          <p v-else class="field-hint">
            整行写下来就行，会自动拆成程序和参数。带空格的部分用引号括起来，例如
            <code>node "my script.js"</code>。Windows 上 <code>pnpm</code>、<code>npm</code>
            这类命令会自动匹配 <code>.cmd</code>，不用写全路径。
          </p>
        </div>

        <div class="field">
          <span class="field-label">将执行</span>
          <div class="preview mono">
            <span v-if="effective.program === ''" class="preview__empty">还没填命令</span>
            <span v-else-if="executionMode === 'shell'" class="preview__script">{{
              shellScriptPreview
            }}</span>
            <template v-else>
              <span class="preview__program">{{ effective.program }}</span>
              <span v-for="(argument, index) in effective.args" :key="index" class="preview__arg">
                {{ argument }}
              </span>
            </template>
          </div>
          <p v-if="!commandLineIsExact" class="field-error">
            这条命令没法用一行完整表示，请在下面逐项编辑；上面的命令行仅供参考。
          </p>
          <p v-else class="field-hint">
            工作目录：<code>{{ cwd.trim() === "" ? projectRoot : cwd.trim() }}</code>
          </p>
        </div>

        <details
          class="advanced"
          :open="advancedOpen"
          @toggle="advancedOpen = ($event.target as HTMLDetailsElement).open"
        >
          <summary>逐项编辑程序与参数</summary>
          <div class="advanced__body">
            <div class="field">
              <label for="command-program">程序</label>
              <div class="row">
                <input
                  id="command-program"
                  v-model="program"
                  class="input mono"
                  type="text"
                  spellcheck="false"
                  placeholder="pnpm"
                />
                <button type="button" class="button" @click="browseProgram">选择文件…</button>
              </div>
            </div>

            <div class="field">
              <span class="field-label">参数</span>
              <ArgsEditor v-model="args" :max-args="MAX_ARGS" />
              <p v-if="errorFor('args')" class="field-error">{{ errorFor("args") }}</p>
            </div>
          </div>
        </details>

        <div class="field">
          <label for="command-cwd">工作目录</label>
          <div class="row">
            <input
              id="command-cwd"
              v-model="cwd"
              class="input mono"
              type="text"
              spellcheck="false"
              :placeholder="projectRoot"
              :aria-invalid="errorFor('cwd') !== null"
            />
            <button type="button" class="button" @click="browseCwd">选择目录…</button>
          </div>
          <p v-if="errorFor('cwd')" id="command-cwd-error" class="field-error">
            {{ errorFor("cwd") }}
          </p>
          <p v-else class="field-hint">留空表示使用项目根目录；相对路径必须位于项目根目录内。</p>
        </div>

        <div class="field">
          <span class="field-label">环境变量</span>
          <EnvEditor v-model="env" :max-vars="MAX_ENV_VARS" />
          <p v-if="errorFor('env')" class="field-error">{{ errorFor("env") }}</p>
          <p v-else class="field-hint">敏感变量的值默认遮罩，也不会写入日志或诊断导出。</p>
        </div>

        <div class="grid">
          <div class="field">
            <label for="command-mode">执行方式</label>
            <SelectMenu
              id="command-mode"
              :model-value="executionMode"
              :options="EXECUTION_MODES.map((mode) => ({ value: mode.value, label: mode.label }))"
              @update:model-value="onExecutionModeSelect"
            />
            <p :class="executionMode === 'shell' ? 'field-error' : 'field-hint'">
              {{ EXECUTION_MODES.find((mode) => mode.value === executionMode)?.hint }}
            </p>
          </div>

          <div class="field">
            <label for="command-restart">重启策略</label>
            <SelectMenu
              id="command-restart"
              v-model="restartPolicy"
              :options="RESTART_POLICIES.map((policy) => ({ value: policy.value, label: policy.label }))"
            />
            <p class="field-hint">
              {{ RESTART_POLICIES.find((policy) => policy.value === restartPolicy)?.hint }}
            </p>
          </div>

          <div class="field">
            <label for="command-timeout">优雅停止超时（毫秒）</label>
            <input
              id="command-timeout"
              v-model.number="stopTimeoutMs"
              class="input"
              type="number"
              :min="MIN_STOP_TIMEOUT_MS"
              :max="MAX_STOP_TIMEOUT_MS"
              step="100"
              :aria-invalid="errorFor('stopTimeoutMs') !== null"
            />
            <p v-if="errorFor('stopTimeoutMs')" id="command-timeout-error" class="field-error">
              {{ errorFor("stopTimeoutMs") }}
            </p>
            <p v-else class="field-hint">超时后强制终止整棵进程树。</p>
          </div>

          <div class="field">
            <span class="field-label">自动启动</span>
            <label class="checkbox">
              <input v-model="autostart" type="checkbox" />
              守护进程启动时自动运行
            </label>
          </div>
        </div>

        <p v-if="generalError" class="field-error" role="alert">{{ generalError }}</p>

        <div class="actions">
          <button type="button" class="button" :disabled="submitting" @click="requestClose">
            取消
          </button>
          <button type="submit" class="button button--primary" :disabled="submitting">
            {{ submitting ? "保存中…" : "保存" }}
          </button>
        </div>
      </form>
    </div>
  </Transition>
</template>

<style scoped>
.overlay {
  position: fixed;
  inset: 0;
  z-index: 50;
  display: grid;
  place-items: center;
  padding: var(--space-4);
  background: var(--overlay);
}

.dialog {
  display: grid;
  gap: var(--space-3);
  width: min(680px, 100%);
  max-height: calc(100vh - 48px);
  overflow-y: auto;
  padding: var(--space-4);
  box-shadow: var(--shadow-lg);
}

.grid {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(240px, 1fr));
  gap: var(--space-3);
}

.chips {
  display: flex;
  flex-wrap: wrap;
  gap: var(--space-2);
}

.chip {
  display: inline-flex;
  align-items: baseline;
  gap: var(--space-2);
  padding: var(--space-1) var(--space-3);
  border: 1px solid transparent;
  border-radius: var(--radius-pill);
  background: var(--surface-control);
  color: var(--text-default);
  font: inherit;
  cursor: pointer;
  transition: background var(--transition), border-color var(--transition);
}

.chip:hover {
  background: var(--surface-hover);
}

.chip__label {
  font-family: var(--font-mono);
  font-size: 0.875rem;
}

.chip__source {
  color: var(--text-muted);
  font-size: 0.75rem;
}

.preview {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--space-2);
  min-height: 38px;
  padding: var(--space-2) var(--space-3);
  border: none;
  border-radius: var(--radius-md);
  background: var(--surface-control);
  font-size: 0.875rem;
}

.preview__empty {
  color: var(--text-muted);
}

.preview__program {
  font-weight: 600;
  color: var(--text-strong);
}

.preview__script {
  font-weight: 600;
  color: var(--text-strong);
  white-space: pre-wrap;
  overflow-wrap: anywhere;
}

/* Each argument is boxed so it is obvious where the daemon draws the lines. */
.preview__arg {
  padding: 0 var(--space-2);
  border: none;
  border-radius: var(--radius-sm);
  background: var(--surface-raised);
  box-shadow: var(--shadow-sm);
  color: var(--text-default);
}

.advanced {
  border: none;
  border-radius: var(--radius-md);
  padding: var(--space-2) var(--space-3);
  background: var(--surface-control);
}

.advanced summary {
  cursor: pointer;
  color: var(--text-muted);
  font-size: 0.875rem;
}

.advanced__body {
  display: grid;
  gap: var(--space-3);
  padding-top: var(--space-3);
}

.actions {
  display: flex;
  justify-content: flex-end;
  gap: var(--space-2);
}
</style>
