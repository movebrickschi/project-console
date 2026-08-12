<script setup lang="ts">
import { computed, onMounted, ref, watch } from "vue";
import { RouterLink, useRouter } from "vue-router";

import { openProjectLocation, type ProjectLocationTarget } from "../api/client";
import { toDaemonError } from "../api/errors";
import type { Command } from "../api/generated";
import CommandsPanel from "../components/CommandsPanel.vue";
import ConfirmDialog from "../components/ConfirmDialog.vue";
import ErrorNotice from "../components/ErrorNotice.vue";
import LoadingState from "../components/LoadingState.vue";
import MenuButton from "../components/MenuButton.vue";
import ProjectFormDialog from "../components/ProjectFormDialog.vue";
import { useCommandsStore } from "../stores/commands";
import { useProjectsStore } from "../stores/projects";
import { isActiveRun, useRunsStore } from "../stores/runs";
import { useUiStore } from "../stores/ui";

const props = defineProps<{ projectId: string; focusCommandId?: string | null }>();

const router = useRouter();
const projects = useProjectsStore();
const commands = useCommandsStore();
const runs = useRunsStore();
const ui = useUiStore();

const formOpen = ref(false);
const pendingAction = ref<"archive" | "restore" | "delete" | null>(null);
const busy = ref(false);
const loading = ref(false);

const project = computed(() => projects.detail(props.projectId));
const projectCommands = computed(() => commands.list(props.projectId));
const activeCount = computed(
  () => projectCommands.value.filter((command) => isActiveRun(runs.active(command.id))).length,
);
const autostartCount = computed(
  () => projectCommands.value.filter((command) => command.autostart).length,
);

function inspect(command: Command): void {
  void router.push({ name: "runs", query: { commandId: command.id } });
}

const confirmCopy = computed(() => {
  const target = project.value;
  if (pendingAction.value === null || target === null) {
    return null;
  }
  switch (pendingAction.value) {
    case "archive":
      return {
        title: "归档项目",
        message: target.pinned
          ? `归档「${target.name}」后它会从默认列表中隐藏并取消置顶。`
          : `归档「${target.name}」后它会从默认列表中隐藏。`,
        confirmLabel: "归档",
        danger: false,
      };
    case "restore":
      return {
        title: "恢复项目",
        message: `将「${target.name}」恢复到未归档状态。`,
        confirmLabel: "恢复",
        danger: false,
      };
    default:
      return {
        title: "永久删除项目",
        message: `永久删除「${target.name}」无法撤销，且必须先删除其命令与历史。`,
        confirmLabel: "永久删除",
        danger: true,
      };
  }
});

async function openLocation(target: ProjectLocationTarget): Promise<void> {
  if (project.value === null) {
    return;
  }
  try {
    await openProjectLocation(project.value.id, target);
  } catch (caught) {
    ui.reportError(toDaemonError(caught), "打开失败");
  }
}

async function copyPath(): Promise<void> {
  const target = project.value;
  if (target === null) {
    return;
  }
  try {
    await navigator.clipboard.writeText(target.rootPath);
    ui.notify("success", "路径已复制");
  } catch {
    ui.notify("info", "无法访问剪贴板，请手动复制路径");
  }
}

async function load(): Promise<void> {
  if (props.projectId === "") {
    return;
  }
  loading.value = true;
  try {
    // Commands and runs are loaded by the panel that renders them.
    await projects.fetchDetail(props.projectId);
  } finally {
    loading.value = false;
  }
}

async function confirmAction(): Promise<void> {
  const target = project.value;
  if (pendingAction.value === null || target === null) {
    return;
  }
  busy.value = true;
  try {
    if (pendingAction.value === "archive") {
      await projects.archiveProject(target.id);
    } else if (pendingAction.value === "restore") {
      await projects.restoreProject(target.id);
    } else {
      await projects.remove(target.id, true);
      await router.push({ name: "projects" });
    }
    pendingAction.value = null;
  } catch (caught) {
    ui.reportError(toDaemonError(caught), "操作失败");
  } finally {
    busy.value = false;
  }
}

onMounted(() => void load());
watch(() => props.projectId, () => void load());
</script>

<template>
  <section class="view">
    <nav class="breadcrumb">
      <RouterLink :to="{ name: 'projects' }">项目</RouterLink>
      <span aria-hidden="true">/</span>
      <span class="muted truncate">{{ project?.name ?? projectId }}</span>
    </nav>

    <ErrorNotice
      v-if="project === null && projects.error"
      :error="projects.error"
      @retry="load()"
    />
    <LoadingState v-else-if="project === null" label="读取项目" />

    <template v-else>
      <header class="head">
        <div class="head-main">
          <h1>{{ project.name }}</h1>
          <p class="muted mono path" :title="project.rootPath">{{ project.rootPath }}</p>
          <p v-if="project.description" class="description">{{ project.description }}</p>
          <div class="row row--wrap">
            <span v-if="project.archived" class="tag tag--warn">已归档</span>
            <span v-for="tag in project.tags" :key="tag" class="tag">{{ tag }}</span>
          </div>
        </div>
        <div class="row head-actions">
          <button
            type="button"
            class="button"
            :title="`在资源管理器中打开 ${project.rootPath}`"
            @click="openLocation('fileManager')"
          >
            目录
          </button>
          <button
            type="button"
            class="button"
            :title="`在终端中打开 ${project.rootPath}`"
            @click="openLocation('terminal')"
          >
            终端
          </button>
          <button type="button" class="button" @click="formOpen = true">编辑</button>
          <MenuButton :label="`「${project.name}」的更多操作`">
            <button type="button" role="menuitem" class="menu-item" @click="copyPath">
              复制路径
            </button>
            <button
              v-if="!project.archived"
              type="button"
              role="menuitem"
              class="menu-item"
              @click="pendingAction = 'archive'"
            >
              归档
            </button>
            <button
              v-else
              type="button"
              role="menuitem"
              class="menu-item"
              @click="pendingAction = 'restore'"
            >
              恢复
            </button>
            <div class="menu-separator" role="separator"></div>
            <button
              type="button"
              role="menuitem"
              class="menu-item menu-item--danger"
              @click="pendingAction = 'delete'"
            >
              删除
            </button>
          </MenuButton>
        </div>
      </header>

      <div class="grid">
        <div class="card panel">
          <div class="panel-title"><h2>基本信息</h2></div>
          <dl class="rows">
            <dt>根目录</dt>
            <dd class="mono">{{ project.rootPath }}</dd>
            <dt>Git 仓库</dt>
            <dd>
              <template v-if="project.git?.isRepository">
                <span class="tag">{{ project.git.branch ?? "未知分支" }}</span>
                <span v-if="project.git.remoteUrl" class="muted mono remote">
                  {{ project.git.remoteUrl }}
                </span>
              </template>
              <span v-else class="muted">不是 Git 仓库或无法探测</span>
            </dd>
            <dt>创建时间</dt>
            <dd class="mono">{{ project.createdAt }}</dd>
            <dt>更新时间</dt>
            <dd class="mono">{{ project.updatedAt }}</dd>
          </dl>
        </div>

        <div class="card panel">
          <div class="panel-title">
            <h2>概览</h2>
            <span class="muted">{{ projectCommands.length }} 条命令</span>
          </div>
          <dl class="rows">
            <dt>活动运行</dt>
            <dd>{{ activeCount }}</dd>
            <dt>自动启动</dt>
            <dd>{{ autostartCount }}</dd>
          </dl>
        </div>
      </div>

      <CommandsPanel
        :project="project"
        :focus-command-id="focusCommandId ?? null"
        @inspect="inspect"
      />
    </template>

    <ProjectFormDialog :open="formOpen" :project="project" @close="formOpen = false" />

    <ConfirmDialog
      v-if="confirmCopy"
      :open="true"
      :title="confirmCopy.title"
      :message="confirmCopy.message"
      :confirm-label="confirmCopy.confirmLabel"
      :danger="confirmCopy.danger"
      :busy="busy"
      @cancel="pendingAction = null"
      @confirm="confirmAction"
    />
  </section>
</template>

<style scoped>
.view {
  display: grid;
  gap: var(--space-3);
  align-content: start;
}

.breadcrumb {
  display: flex;
  align-items: center;
  gap: var(--space-2);
  font-size: 12px;
}

.head {
  display: flex;
  align-items: flex-start;
  justify-content: space-between;
  gap: var(--space-3);
}

.head-main {
  display: grid;
  gap: var(--space-1);
  min-width: 0;
}

.head-actions {
  flex: none;
}

.path {
  overflow-wrap: anywhere;
}


.description {
  font-size: 13px;
}

.grid {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(320px, 1fr));
  gap: var(--space-3);
  align-items: start;
}

.panel {
  overflow: hidden;
}

.rows {
  display: grid;
  grid-template-columns: 96px minmax(0, 1fr);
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
  overflow-wrap: anywhere;
}

.remote {
  display: block;
  margin-top: 2px;
}

.commands {
  display: grid;
  margin: 0;
  padding: 0;
  list-style: none;
}

.command {
  display: flex;
  align-items: center;
  gap: var(--space-2);
  padding: var(--space-2) var(--space-4);
  border-bottom: 1px solid var(--line-soft);
}

.command:last-child {
  border-bottom: none;
}

.command-main {
  display: grid;
  flex: 1;
  min-width: 0;
}
</style>
