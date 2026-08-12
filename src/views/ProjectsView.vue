<script setup lang="ts">
import { computed, onMounted, ref } from "vue";
import { RouterLink } from "vue-router";

import { openProjectLocation, type ProjectLocationTarget } from "../api/client";
import { toDaemonError } from "../api/errors";
import type { Project, ProjectArchiveFilter, ProjectSort } from "../api/generated";
import ConfirmDialog from "../components/ConfirmDialog.vue";
import EmptyState from "../components/EmptyState.vue";
import ErrorNotice from "../components/ErrorNotice.vue";
import LoadingState from "../components/LoadingState.vue";
import MenuButton from "../components/MenuButton.vue";
import ProjectFormDialog from "../components/ProjectFormDialog.vue";
import { useProjectsStore } from "../stores/projects";
import { useUiStore } from "../stores/ui";

type PendingAction = "archive" | "restore" | "delete";

const projects = useProjectsStore();
const ui = useUiStore();

const formOpen = ref(false);
const editing = ref<Project | null>(null);
const pending = ref<{ action: PendingAction; project: Project } | null>(null);
const busy = ref(false);
const pinning = ref<string | null>(null);
const menuOpenFor = ref<string | null>(null);

const ARCHIVE_FILTERS: { value: ProjectArchiveFilter; label: string }[] = [
  { value: "active", label: "未归档" },
  { value: "archived", label: "已归档" },
  { value: "all", label: "全部" },
];

const SORTS: { value: ProjectSort; label: string }[] = [
  { value: "name", label: "名称" },
  { value: "updatedAt", label: "更新时间" },
  { value: "createdAt", label: "创建时间" },
];

const confirmCopy = computed(() => {
  const request = pending.value;
  if (request === null) {
    return null;
  }
  switch (request.action) {
    case "archive":
      return {
        title: "归档项目",
        message: request.project.pinned
          ? `归档「${request.project.name}」后它会从默认列表中隐藏并取消置顶，命令与历史保留。`
          : `归档「${request.project.name}」后它会从默认列表中隐藏，命令与历史保留。`,
        confirmLabel: "归档",
        danger: false,
      };
    case "restore":
      return {
        title: "恢复项目",
        message: `将「${request.project.name}」恢复到未归档状态。`,
        confirmLabel: "恢复",
        danger: false,
      };
    default:
      return {
        title: "永久删除项目",
        message: `永久删除「${request.project.name}」无法撤销。`,
        confirmLabel: "永久删除",
        danger: true,
      };
  }
});

function openCreate(): void {
  editing.value = null;
  formOpen.value = true;
}

function openEdit(project: Project): void {
  editing.value = project;
  formOpen.value = true;
}

function requestAction(action: PendingAction, project: Project): void {
  pending.value = { action, project };
}

async function togglePin(project: Project): Promise<void> {
  pinning.value = project.id;
  try {
    await projects.setPinned(project.id, !project.pinned);
  } catch (caught) {
    ui.reportError(toDaemonError(caught), "操作失败");
  } finally {
    pinning.value = null;
  }
}

async function openLocation(project: Project, target: ProjectLocationTarget): Promise<void> {
  try {
    await openProjectLocation(project.id, target);
  } catch (caught) {
    ui.reportError(toDaemonError(caught), "打开失败");
  }
}

async function copyPath(project: Project): Promise<void> {
  try {
    await navigator.clipboard.writeText(project.rootPath);
    ui.notify("success", "路径已复制");
  } catch {
    ui.notify("info", "无法访问剪贴板，请手动复制路径");
  }
}

async function confirmAction(): Promise<void> {
  const request = pending.value;
  if (request === null) {
    return;
  }
  busy.value = true;
  try {
    if (request.action === "archive") {
      await projects.archiveProject(request.project.id);
    } else if (request.action === "restore") {
      await projects.restoreProject(request.project.id);
    } else {
      await projects.remove(request.project.id, true);
    }
    pending.value = null;
  } catch (caught) {
    ui.reportError(toDaemonError(caught), "操作失败");
  } finally {
    busy.value = false;
  }
}

function toggleTag(tag: string): void {
  projects.selectedTags = projects.selectedTags.includes(tag)
    ? projects.selectedTags.filter((candidate) => candidate !== tag)
    : [...projects.selectedTags, tag];
}

function clearFilters(): void {
  projects.query = "";
  projects.selectedTags = [];
  projects.archived = "active";
}

onMounted(() => {
  void projects.ensureLoaded();
});
</script>

<template>
  <section class="view">
    <header class="view-header">
      <div>
        <h1>项目</h1>
        <p class="muted">共 {{ projects.total }} 个项目</p>
      </div>
      <div class="row">
        <button
          type="button"
          class="button"
          :disabled="projects.loading"
          @click="projects.refresh()"
        >
          刷新
        </button>
        <button type="button" class="button button--primary" @click="openCreate">新增项目</button>
      </div>
    </header>

    <div class="filters card">
      <div class="field search">
        <label class="visually-hidden" for="project-search">搜索项目</label>
        <input
          id="project-search"
          v-model="projects.query"
          class="input"
          type="search"
          placeholder="按名称、描述或路径搜索"
        />
      </div>

      <div class="field">
        <label class="visually-hidden" for="project-archive-filter">归档过滤</label>
        <select id="project-archive-filter" v-model="projects.archived" class="select">
          <option v-for="filter in ARCHIVE_FILTERS" :key="filter.value" :value="filter.value">
            {{ filter.label }}
          </option>
        </select>
      </div>

      <div class="field">
        <label class="visually-hidden" for="project-sort">排序</label>
        <select id="project-sort" v-model="projects.sort" class="select">
          <option v-for="option in SORTS" :key="option.value" :value="option.value">
            按{{ option.label }}
          </option>
        </select>
      </div>

      <button
        type="button"
        class="button"
        :aria-pressed="projects.descending"
        :title="projects.descending ? '降序' : '升序'"
        @click="projects.descending = !projects.descending"
      >
        {{ projects.descending ? "降序" : "升序" }}
      </button>

      <button
        v-if="projects.hasFilters"
        type="button"
        class="button button--ghost"
        @click="clearFilters"
      >
        清除筛选
      </button>
    </div>

    <div v-if="projects.availableTags.length > 0" class="row row--wrap tag-filter">
      <button
        v-for="tag in projects.availableTags"
        :key="tag"
        type="button"
        class="tag tag--button"
        :class="{ 'tag--active': projects.selectedTags.includes(tag) }"
        :aria-pressed="projects.selectedTags.includes(tag)"
        @click="toggleTag(tag)"
      >
        {{ tag }}
      </button>
    </div>

    <ErrorNotice v-if="projects.error" :error="projects.error" @retry="projects.refresh()" />
    <LoadingState v-else-if="projects.loading && !projects.loaded" />
    <EmptyState
      v-else-if="projects.isEmpty && projects.hasFilters"
      title="没有符合条件的项目"
      description="调整搜索词、标签或归档过滤后再试。"
    >
      <button type="button" class="button" @click="clearFilters">清除筛选</button>
    </EmptyState>
    <EmptyState
      v-else-if="projects.isEmpty"
      title="还没有登记项目"
      description="登记本地项目后即可维护命令并启动服务。"
    >
      <button type="button" class="button button--primary" @click="openCreate">新增项目</button>
    </EmptyState>

    <TransitionGroup v-else tag="ul" name="card" class="list">
      <li
        v-for="project in projects.items"
        :key="project.id"
        class="card item"
        :class="{ 'item--raised': menuOpenFor === project.id }"
      >
        <div class="item-head">
          <RouterLink
            class="item-name"
            :to="{ name: 'project-detail', params: { projectId: project.id } }"
          >
            {{ project.name }}
          </RouterLink>
          <span v-if="project.pinned" class="tag tag--pinned">已置顶</span>
          <span v-if="project.archived" class="tag tag--warn">已归档</span>
          <span v-if="project.git?.isRepository" class="tag">
            {{ project.git.branch ?? "git" }}
          </span>
          <span class="spacer"></span>
          <div class="row item-actions">
            <button
              type="button"
              class="button button--small"
              :title="`在资源管理器中打开 ${project.rootPath}`"
              @click="openLocation(project, 'fileManager')"
            >
              目录
            </button>
            <button
              type="button"
              class="button button--small"
              :title="`在终端中打开 ${project.rootPath}`"
              @click="openLocation(project, 'terminal')"
            >
              终端
            </button>
            <MenuButton
              :label="`「${project.name}」的更多操作`"
              @toggle="menuOpenFor = $event ? project.id : null"
            >
              <button type="button" role="menuitem" class="menu-item" @click="copyPath(project)">
                复制路径
              </button>
              <button
                v-if="!project.archived"
                type="button"
                role="menuitem"
                class="menu-item"
                :disabled="pinning === project.id"
                @click="togglePin(project)"
              >
                {{ project.pinned ? "取消置顶" : "置顶" }}
              </button>
              <button type="button" role="menuitem" class="menu-item" @click="openEdit(project)">
                编辑
              </button>
              <button
                v-if="!project.archived"
                type="button"
                role="menuitem"
                class="menu-item"
                @click="requestAction('archive', project)"
              >
                归档
              </button>
              <button
                v-else
                type="button"
                role="menuitem"
                class="menu-item"
                @click="requestAction('restore', project)"
              >
                恢复
              </button>
              <div class="menu-separator" role="separator"></div>
              <button
                type="button"
                role="menuitem"
                class="menu-item menu-item--danger"
                @click="requestAction('delete', project)"
              >
                删除
              </button>
            </MenuButton>
          </div>
        </div>
        <p class="muted mono truncate item-path" :title="project.rootPath">
          {{ project.rootPath }}
        </p>
        <p v-if="project.description" class="item-description">{{ project.description }}</p>
        <div v-if="project.tags.length > 0" class="row row--wrap">
          <span v-for="tag in project.tags" :key="tag" class="tag">{{ tag }}</span>
        </div>
      </li>
    </TransitionGroup>

    <div v-if="projects.hasMore" class="more">
      <p class="muted">已显示 {{ projects.items.length }} / {{ projects.total }} 个项目</p>
      <button
        type="button"
        class="button"
        :disabled="projects.loadingMore"
        @click="projects.loadMore()"
      >
        {{ projects.loadingMore ? "加载中…" : "加载更多" }}
      </button>
    </div>

    <ProjectFormDialog
      :open="formOpen"
      :project="editing"
      @close="formOpen = false"
    />

    <ConfirmDialog
      v-if="confirmCopy && pending"
      :open="true"
      :title="confirmCopy.title"
      :message="confirmCopy.message"
      :confirm-label="confirmCopy.confirmLabel"
      :danger="confirmCopy.danger"
      :busy="busy"
      :detail="pending.project.rootPath"
      @cancel="pending = null"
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

.view-header {
  display: flex;
  align-items: flex-start;
  justify-content: space-between;
  gap: var(--space-3);
}

.filters {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--space-2);
  padding: var(--space-3);
}

.search {
  flex: 1;
  min-width: 220px;
}

.tag-filter {
  padding: 0 var(--space-1);
}

.list {
  /* Cards on their way out are taken out of flow so the rest can close the gap
     around them; they need this to be the box they are positioned against. */
  position: relative;
  display: grid;
  gap: var(--space-2);
  margin: 0;
  padding: 0;
  list-style: none;
}

.item {
  position: relative;
  display: grid;
  gap: var(--space-1);
  padding: var(--space-3);
  transition:
    box-shadow var(--duration-2) var(--ease-out),
    transform var(--duration-2) var(--ease-out);
}

.item:hover {
  transform: translateY(-1px);
  box-shadow: var(--shadow-md);
}

/* Hovering a card lifts it into its own stacking context, so the card holding
   an open menu has to outrank the one the pointer travels onto next. */
.item--raised {
  z-index: 2;
}

/* Sorting and filtering rearrange this list under the user rather than
   replacing it, so the cards travel to their new places instead of teleporting
   and leaving them to work out what moved. */
.card-move {
  transition: transform var(--duration-3) var(--ease-out);
}

.card-enter-active {
  transition:
    opacity var(--duration-2) var(--ease-out),
    transform var(--duration-2) var(--ease-out);
}

.card-leave-active {
  position: absolute;
  width: 100%;
  transition:
    opacity var(--duration-1) var(--ease-in),
    transform var(--duration-1) var(--ease-in);
}

.card-enter-from,
.card-leave-to {
  opacity: 0;
  transform: scale(0.98);
}

.item-head {
  display: flex;
  align-items: center;
  gap: var(--space-2);
}

/* A long name gives way to the actions rather than shoving them off the card. */
.item-name {
  overflow: hidden;
  color: var(--text-strong);
  font-size: 14px;
  font-weight: 650;
  white-space: nowrap;
  text-overflow: ellipsis;
}

/* Pinned rows already lead the list; the badge only has to explain why they are
   sitting above a sort the user chose, so it stays softer than a filled tag. */
.tag--pinned {
  border-color: transparent;
  background: var(--accent-soft);
  color: var(--accent);
}

.item-description {
  font-size: 13px;
}

/* The actions keep their width; the name and tags before them give way. */
.item-actions {
  flex: none;
}

.item-path {
  margin: 0;
}

.more {
  display: flex;
  align-items: center;
  justify-content: center;
  gap: var(--space-2);
  padding: var(--space-2);
}
</style>
