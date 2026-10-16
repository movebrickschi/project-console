import { defineStore } from "pinia";
import { computed, ref, watch } from "vue";

import { api } from "../api/client";
import { toDaemonError, type DaemonError } from "../api/errors";
import type {
  ListProjectsParams,
  Project,
  ProjectArchiveFilter,
  ProjectId,
  ProjectSort,
} from "../api/generated";
import { useConnectionStore } from "./connection";
import { useUiStore } from "./ui";

const PAGE_LIMIT = 200;
const REFRESH_DEBOUNCE_MS = 150;

/** Project list, filters and detail cache. */
export const useProjectsStore = defineStore("projects", () => {
  const ui = useUiStore();
  const connection = useConnectionStore();

  const items = ref<Project[]>([]);
  const total = ref(0);
  const loading = ref(false);
  const loadingMore = ref(false);
  const error = ref<DaemonError | null>(null);
  const loaded = ref(false);

  const query = ref("");
  const selectedTags = ref<string[]>([]);
  const archived = ref<ProjectArchiveFilter>("active");
  const sort = ref<ProjectSort>("name");
  const descending = ref(false);

  const details = ref<Record<string, Project>>({});

  let refreshTimer: number | null = null;

  const availableTags = computed(() => {
    const tags = new Set<string>();
    for (const project of items.value) {
      for (const tag of project.tags) {
        tags.add(tag);
      }
    }
    return [...tags].sort((left, right) => left.localeCompare(right));
  });

  const isEmpty = computed(() => !loading.value && items.value.length === 0);
  /** The daemon caps a page at 200, so bigger lists arrive one page at a time. */
  const hasMore = computed(() => items.value.length < total.value);
  const hasFilters = computed(
    () => query.value.trim() !== "" || selectedTags.value.length > 0 || archived.value !== "active",
  );

  function listParams(offset: number): ListProjectsParams {
    const trimmed = query.value.trim();
    return {
      query: trimmed === "" ? null : trimmed,
      tags: [...selectedTags.value],
      archived: archived.value,
      sort: sort.value,
      descending: descending.value,
      offset,
      limit: PAGE_LIMIT,
    };
  }

  /** Reloads the authoritative list snapshot, back to the first page. */
  /** Bumped per refresh; a reply for older filters (or a stale page) is dropped. */
  let listSeq = 0;

  async function refresh(): Promise<void> {
    listSeq += 1;
    const seq = listSeq;
    loading.value = true;
    try {
      const result = await api.listProjects(listParams(0));
      if (seq !== listSeq) {
        return;
      }
      items.value = result.items;
      total.value = result.total;
      error.value = null;
      loaded.value = true;
      for (const project of result.items) {
        details.value[project.id] = project;
      }
    } catch (caught) {
      if (seq === listSeq) {
        error.value = toDaemonError(caught);
      }
    } finally {
      if (seq === listSeq) {
        loading.value = false;
      }
    }
  }

  /** Appends the next page. Any refresh returns the list to page one. */
  async function loadMore(): Promise<void> {
    if (loading.value || loadingMore.value || !hasMore.value) {
      return;
    }
    loadingMore.value = true;
    const seq = listSeq;
    try {
      const result = await api.listProjects(listParams(items.value.length));
      if (seq !== listSeq) {
        return;
      }
      const known = new Set(items.value.map((project) => project.id));
      items.value = [
        ...items.value,
        ...result.items.filter((project) => !known.has(project.id)),
      ];
      total.value = result.total;
      error.value = null;
      for (const project of result.items) {
        details.value[project.id] = project;
      }
    } catch (caught) {
      error.value = toDaemonError(caught);
    } finally {
      loadingMore.value = false;
    }
  }

  function scheduleRefresh(): void {
    if (refreshTimer !== null) {
      window.clearTimeout(refreshTimer);
    }
    refreshTimer = window.setTimeout(() => {
      refreshTimer = null;
      void refresh();
    }, REFRESH_DEBOUNCE_MS);
  }

  let loadFlight: Promise<void> | null = null;

  /** Loads once per mounted view; reconnects reload through the epoch watcher. */
  async function ensureLoaded(): Promise<void> {
    if (loaded.value) {
      return;
    }
    if (loadFlight !== null) {
      await loadFlight;
      return;
    }
    loadFlight = refresh().finally(() => {
      loadFlight = null;
    });
    await loadFlight;
  }

  async function fetchDetail(projectId: ProjectId): Promise<Project | null> {
    try {
      const result = await api.getProject({ projectId });
      details.value[projectId] = result.project;
      return result.project;
    } catch (caught) {
      const failure = toDaemonError(caught);
      error.value = failure;
      return null;
    }
  }

  function detail(projectId: ProjectId): Project | null {
    return details.value[projectId] ?? null;
  }

  async function create(input: {
    name: string;
    rootPath: string;
    description: string;
    tags: string[];
  }): Promise<Project> {
    const result = await api.createProject(input);
    details.value[result.project.id] = result.project;
    await refresh();
    ui.notify("success", `已创建项目「${result.project.name}」`);
    return result.project;
  }

  async function update(
    projectId: ProjectId,
    input: { name: string; rootPath: string; description: string; tags: string[] },
  ): Promise<Project> {
    const result = await api.updateProject({ projectId, ...input });
    details.value[projectId] = result.project;
    await refresh();
    ui.notify("success", "项目已更新");
    return result.project;
  }

  async function archiveProject(projectId: ProjectId): Promise<void> {
    const result = await api.archiveProject({ projectId });
    details.value[projectId] = result.project;
    await refresh();
    ui.notify("success", "项目已归档");
  }

  async function restoreProject(projectId: ProjectId): Promise<void> {
    const result = await api.restoreProject({ projectId });
    details.value[projectId] = result.project;
    await refresh();
    ui.notify("success", "项目已恢复");
  }

  async function setPinned(projectId: ProjectId, pinned: boolean): Promise<void> {
    const result = await api.setProjectPinned({ projectId, pinned });
    details.value[projectId] = result.project;
    await refresh();
    ui.notify("success", pinned ? "项目已置顶" : "已取消置顶");
  }

  /** Permanent delete is explicit; the daemon rejects it when history exists. */
  async function remove(projectId: ProjectId, permanent: boolean): Promise<boolean> {
    const result = await api.deleteProject({ projectId, permanent });
    if (result.deleted) {
      delete details.value[projectId];
    }
    await refresh();
    ui.notify("success", result.deleted ? "项目已删除" : "项目已归档");
    return result.deleted;
  }

  connection.addEventListener((notification) => {
    switch (notification.type) {
      case "project.created":
      case "project.updated":
        details.value[notification.payload.project.id] = notification.payload.project;
        scheduleRefresh();
        break;
      case "project.archived":
      case "project.restored":
        scheduleRefresh();
        break;
      case "project.deleted":
        delete details.value[notification.payload.projectId];
        scheduleRefresh();
        break;
      default:
        break;
    }
  });

  // Filters are server side, so any change reloads the snapshot.
  watch([query, selectedTags, archived, sort, descending], () => {
    if (loaded.value || loading.value) {
      scheduleRefresh();
    }
  });

  watch(
    () => connection.sessionEpoch,
    (epoch) => {
      if (epoch === 0) {
        return;
      }
      void refresh();
    },
  );

  return {
    items,
    total,
    loading,
    loadingMore,
    error,
    loaded,
    query,
    selectedTags,
    archived,
    sort,
    descending,
    availableTags,
    isEmpty,
    hasFilters,
    hasMore,
    ensureLoaded,
    refresh,
    loadMore,
    detail,
    fetchDetail,
    create,
    update,
    archiveProject,
    restoreProject,
    setPinned,
    remove,
  };
});
