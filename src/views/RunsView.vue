<script setup lang="ts">
import { computed, onMounted, ref, watch } from "vue";
import { useRoute, useRouter } from "vue-router";

import type { Command, CommandId, Run } from "../api/generated";
import EmptyState from "../components/EmptyState.vue";
import ErrorNotice from "../components/ErrorNotice.vue";
import LogViewer from "../components/LogViewer.vue";
import RunStateBadge from "../components/RunStateBadge.vue";
import SelectMenu from "../components/SelectMenu.vue";
import { useCommandsStore } from "../stores/commands";
import { useProjectsStore } from "../stores/projects";
import {
  isActiveRun,
  runFailed,
  runOutcomeLabel,
  runSucceeded,
  useRunsStore,
} from "../stores/runs";
import { formatTimestamp } from "../utils/format";

const route = useRoute();
const router = useRouter();
const projects = useProjectsStore();
const commands = useCommandsStore();
const runs = useRunsStore();

const selectedCommandId = ref<CommandId | null>(null);
const selectedRunId = ref<string | null>(null);
const loading = ref(false);
/**
 * Why the page could not load. Without it a daemon that refused the lists
 * looked exactly like a machine with no commands, with no way to retry.
 */
const loadError = computed(() => projects.error ?? commands.error ?? runs.error);

interface CommandOption {
  command: Command;
  projectName: string;
  latest: Run | null;
}

/** The local calendar day, which is the one "today" means to whoever is asking. */
function startedToday(run: Run): boolean {
  const started = new Date(run.startedAt);
  if (Number.isNaN(started.getTime())) {
    return false;
  }
  const now = new Date();
  return (
    started.getFullYear() === now.getFullYear() &&
    started.getMonth() === now.getMonth() &&
    started.getDate() === now.getDate()
  );
}

/**
 * Narrowing the run picker, for a command that has restarted enough times that
 * the one run worth reading is hard to pick out of a list of timestamps.
 */
const RUN_FILTERS = [
  { value: "failed", label: "失败", hint: "只看没有正常结束的运行", matches: runFailed },
  { value: "today", label: "今天", hint: "只看今天启动的运行", matches: startedToday },
] as const;

const activeFilters = ref<string[]>([]);

/**
 * Finding one command in a list of everything runnable on the machine. These
 * partition the list rather than overlap: every command's latest run lands in
 * exactly one of them, which is what lets the counts be read as a breakdown.
 */
const STATUS_FILTERS = [
  { value: "all", label: "全部", matches: () => true },
  { value: "active", label: "活动中", matches: (run: Run | null) => isActiveRun(run) },
  {
    value: "succeeded",
    label: "已完成",
    matches: (run: Run | null) => run !== null && runSucceeded(run),
  },
  { value: "failed", label: "失败", matches: (run: Run | null) => run !== null && runFailed(run) },
  { value: "idle", label: "未运行", matches: (run: Run | null) => run === null },
] as const;

/** Set at load: this page is usually opened to check on what is running. */
const statusFilter = ref<string>("active");

const options = computed<CommandOption[]>(() => {
  const list: CommandOption[] = [];
  for (const project of projects.items) {
    for (const command of commands.list(project.id)) {
      list.push({ command, projectName: project.name, latest: runs.latest(command.id) });
    }
  }
  return list.sort((left, right) => {
    const leftActive = isActiveRun(left.latest) ? 0 : 1;
    const rightActive = isActiveRun(right.latest) ? 0 : 1;
    if (leftActive !== rightActive) {
      return leftActive - rightActive;
    }
    return `${left.projectName}${left.command.name}`.localeCompare(
      `${right.projectName}${right.command.name}`,
    );
  });
});

const activeCount = computed(
  () => options.value.filter((option) => isActiveRun(option.latest)).length,
);

/** The filter list with a breakdown of what each one would leave. */
const statusOptions = computed(() =>
  STATUS_FILTERS.map((filter) => ({
    value: filter.value,
    label: filter.label,
    count: options.value.filter((option) => filter.matches(option.latest)).length,
  })),
);

const visibleOptions = computed(() => {
  const filter = STATUS_FILTERS.find((entry) => entry.value === statusFilter.value);
  return filter === undefined
    ? options.value
    : options.value.filter((option) => filter.matches(option.latest));
});

const history = computed(() =>
  selectedCommandId.value === null ? [] : runs.history(selectedCommandId.value),
);

/** Filters narrow rather than widen: two of them leave what satisfies both. */
const visibleHistory = computed(() =>
  history.value.filter((run) =>
    RUN_FILTERS.every(
      (filter) => !activeFilters.value.includes(filter.value) || filter.matches(run),
    ),
  ),
);

function toggleFilter(value: string): void {
  activeFilters.value = activeFilters.value.includes(value)
    ? activeFilters.value.filter((entry) => entry !== value)
    : [...activeFilters.value, value];
}

const selectedCommand = computed(() =>
  selectedCommandId.value === null ? null : commands.find(selectedCommandId.value),
);

const viewerTitle = computed(() => {
  const command = selectedCommand.value;
  if (command === null) {
    return "日志";
  }
  const run = history.value.find((candidate) => candidate.id === selectedRunId.value);
  const suffix = run === undefined ? "" : ` · ${formatTimestamp(run.startedAt)}`;
  return `${command.name}${suffix}`;
});

/** Names where the trip lands, since this view spans every project. */
const commandTitle = computed(() => {
  const command = selectedCommand.value;
  if (command === null) {
    return undefined;
  }
  const project = projects.detail(command.projectId);
  const where = project === null ? "所属项目" : `项目「${project.name}」`;
  return `在${where}中定位命令「${command.name}」`;
});

/** The counterpart of the log shortcut on the command row, and named to match
 *  it: the command this log came from, where it can be edited, stopped or
 *  restarted. Not "back" — this view is reachable without passing through it. */
function openCommand(): void {
  const command = selectedCommand.value;
  if (command === null) {
    return;
  }
  void router.push({
    name: "project-detail",
    params: { projectId: command.projectId },
    query: { commandId: command.id },
  });
}

function selectCommand(commandId: CommandId): void {
  selectedCommandId.value = commandId;
  selectedRunId.value = visibleHistory.value[0]?.id ?? null;
  void router.replace({ name: "runs", query: { commandId } });
  // Shows whatever the project-wide read already had, then replaces it with
  // this command's full history when that arrives; the watcher below picks the
  // selection back up if the run it landed on was only the best guess.
  void runs.loadForCommand(commandId);
}

async function load(): Promise<void> {
  loading.value = true;
  try {
    await projects.ensureLoaded();
    for (const project of projects.items) {
      await commands.ensureLoaded(project.id);
      await runs.loadForProject(project.id);
    }
  } finally {
    loading.value = false;
  }

  const requested = route.query["commandId"];
  const commandId = Array.isArray(requested) ? requested[0] : requested;
  const wanted = typeof commandId === "string" && commandId !== "" ? commandId : null;

  statusFilter.value = initialStatus(wanted);
  const target = wanted ?? visibleOptions.value[0]?.command.id;
  if (target !== undefined) {
    selectCommand(target);
  }
}

/**
 * Opening on 活动中 is only right when there is something active to open on.
 * A quiet machine, or an address naming one particular command, would both
 * otherwise land on a list that does not hold what the reader came for — and
 * an empty list on arrival reads as a broken page rather than as a filter.
 */
function initialStatus(wanted: string | null): string {
  const candidates =
    wanted === null ? options.value : options.value.filter((one) => one.command.id === wanted);
  return candidates.some((option) => isActiveRun(option.latest)) ? "active" : "all";
}

// Keep the newest run selected while the same command keeps restarting, and
// move off one a filter has just hidden rather than leaving the picker blank.
watch(
  visibleHistory,
  (next) => {
    if (selectedRunId.value === null) {
      selectedRunId.value = next[0]?.id ?? null;
      return;
    }
    const stillPresent = next.some((run) => run.id === selectedRunId.value);
    if (!stillPresent) {
      selectedRunId.value = next[0]?.id ?? null;
    }
  },
  { deep: false },
);

async function reload(): Promise<void> {
  if (projects.error !== null) {
    await projects.refresh();
  }
  await load();
}

onMounted(() => void load());
</script>

<template>
  <section class="view">
    <header class="view-header">
      <div>
        <h1>运行与日志</h1>
        <p class="muted">{{ activeCount }} 个活动运行 · 共 {{ options.length }} 条命令</p>
      </div>
    </header>

    <ErrorNotice v-if="!loading && loadError !== null" :error="loadError" @retry="reload" />

    <EmptyState
      v-if="!loading && options.length === 0 && loadError === null"
      title="还没有可观察的命令"
      description="先在项目详情中添加命令并启动，日志会显示在这里。"
    />

    <div v-else-if="loadError === null || options.length > 0" class="layout">
      <aside class="card sidebar">
        <div class="panel-title">
          <h2>命令</h2>
          <label class="visually-hidden" for="command-status">按状态筛选命令</label>
          <SelectMenu
            id="command-status"
            v-model="statusFilter"
            class="status-filter"
            :options="statusOptions.map((option) => ({ value: option.value, label: `${option.label} (${option.count})` }))"
          />
        </div>
        <!-- Narrowing this list does not move the log on the right: the filter
             is here to find a command, and yanking away the log being read
             would be a steep price for typing into a finder. -->
        <ul v-if="visibleOptions.length > 0" class="commands scroll-y">
          <li v-for="option in visibleOptions" :key="option.command.id">
            <button
              type="button"
              class="command"
              :class="{ 'command--selected': option.command.id === selectedCommandId }"
              :aria-current="option.command.id === selectedCommandId"
              @click="selectCommand(option.command.id)"
            >
              <span class="command-name truncate" :title="option.command.name">{{ option.command.name }}</span>
              <span class="muted command-project truncate" :title="option.projectName">{{ option.projectName }}</span>
              <RunStateBadge :run="option.latest" />
            </button>
          </li>
        </ul>
        <p v-else class="muted no-command">没有处于该状态的命令</p>
      </aside>

      <div class="main">
        <!-- Keyed off the unfiltered history on purpose: a filter that matches
             nothing must not take its own switch off the screen with it. -->
        <div v-if="history.length > 0" class="card runs-bar">
          <label class="field-label" for="run-select">运行实例</label>
          <SelectMenu
            v-if="visibleHistory.length > 0 && selectedRunId !== null"
            id="run-select"
            :model-value="selectedRunId"
            :options="visibleHistory.map((run) => ({
              value: run.id,
              label: `${formatTimestamp(run.startedAt)} · ${runOutcomeLabel(run)}`,
            }))"
            @update:model-value="selectedRunId = $event"
          />
          <p v-else class="muted no-match">{{ history.length }} 条运行都不符合筛选条件</p>

          <div class="row run-filters">
            <button
              v-for="filter in RUN_FILTERS"
              :key="filter.value"
              type="button"
              class="tag tag--button"
              :class="{ 'tag--active': activeFilters.includes(filter.value) }"
              :aria-pressed="activeFilters.includes(filter.value)"
              :title="filter.hint"
              @click="toggleFilter(filter.value)"
            >
              {{ filter.label }}
            </button>
          </div>

          <span class="spacer"></span>
          <RunStateBadge :run="history.find((run) => run.id === selectedRunId) ?? null" />
        </div>

        <LogViewer :run-id="selectedRunId" :title="viewerTitle">
          <template #title-actions>
            <button
              v-if="selectedCommand"
              type="button"
              class="button button--small"
              :title="commandTitle"
              @click="openCommand"
            >
              查看命令
            </button>
          </template>
        </LogViewer>
      </div>
    </div>
  </section>
</template>

<style scoped>
.view {
  display: grid;
  grid-template-rows: auto minmax(0, 1fr);
  gap: var(--space-3);
  height: 100%;
  min-height: 0;
}

.view-header {
  display: flex;
  align-items: flex-start;
  justify-content: space-between;
  gap: var(--space-3);
}

.layout {
  display: grid;
  grid-template-columns: 240px minmax(0, 1fr);
  gap: var(--space-3);
  min-height: 0;
}

.sidebar {
  display: grid;
  grid-template-rows: auto minmax(0, 1fr);
  min-height: 0;
  overflow: hidden;
}

/* A panel header is a tight place for a control, so it gives up the full-width
   default and the label goes to the screen reader only. */
.status-filter {
  width: auto;
  min-height: 26px;
  padding: 0 var(--space-2);
  font-size: 12px;
}

.commands {
  display: grid;
  align-content: start;
  margin: 0;
  padding: 0;
  list-style: none;
}

.no-command {
  padding: var(--space-4) var(--space-3);
  font-size: 12px;
}

.command {
  display: grid;
  grid-template-columns: minmax(0, 1fr) auto;
  grid-template-areas: "name badge" "project badge";
  gap: 0 var(--space-2);
  width: 100%;
  padding: var(--space-2) var(--space-3);
  border: none;
  border-bottom: 1px solid var(--line-soft);
  background: none;
  text-align: left;
  cursor: pointer;
  transition: background var(--transition);
}

.command:hover {
  background: var(--surface-hover);
}

.command--selected {
  background: var(--accent-soft);
}

.command-name {
  grid-area: name;
  color: var(--text-strong);
  font-size: 13px;
  font-weight: 650;
}

.command-project {
  grid-area: project;
  font-size: 11px;
}

.command :deep(.badge) {
  grid-area: badge;
  align-self: center;
}

.main {
  display: flex;
  flex-direction: column;
  gap: var(--space-3);
  min-height: 0;
}

.runs-bar {
  display: flex;
  flex: none;
  align-items: center;
  gap: var(--space-2);
  padding: var(--space-2) var(--space-3);
}

/* The run picker above it only exists once a command has history, so the log
   card claims the rest of the column rather than a row chosen in advance. */
.main > .viewer {
  flex: 1;
  min-height: 0;
}

.runs-bar .select-menu {
  width: auto;
  min-width: 260px;
}

/* Sits where the picker would be, so the row keeps its shape while a filter
   is emptying it. */
.no-match {
  min-width: 260px;
  font-size: 12px;
}

.run-filters {
  gap: var(--space-1);
}
</style>
