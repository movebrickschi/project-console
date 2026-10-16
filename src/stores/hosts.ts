import { defineStore } from "pinia";
import { computed, ref, watch } from "vue";

import { api } from "../api/client";
import { toDaemonError, type DaemonError } from "../api/errors";
import type { CreateHostParams, Host, HostId, UpdateHostParams } from "../api/generated";
import { useConnectionStore } from "./connection";
import { useUiStore } from "./ui";

const REFRESH_DEBOUNCE_MS = 150;

/** Registered SSH hosts; secrets never reach this store. */
export const useHostsStore = defineStore("hosts", () => {
  const ui = useUiStore();
  const connection = useConnectionStore();

  const items = ref<Host[]>([]);
  const loading = ref(false);
  const error = ref<DaemonError | null>(null);
  const loaded = ref(false);
  const query = ref("");

  let refreshTimer: number | null = null;

  const isEmpty = computed(() => !loading.value && items.value.length === 0);
  const hasFilters = computed(() => query.value.trim() !== "");

  /** Hosts grouped for display; ungrouped hosts come last. */
  const grouped = computed(() => {
    const groups = new Map<string, Host[]>();
    for (const host of items.value) {
      const key = host.group;
      const bucket = groups.get(key);
      if (bucket === undefined) {
        groups.set(key, [host]);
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
      .map(([group, hosts]) => ({ group, hosts }));
  });

  /** Bumped per refresh so a slower reply for an older search cannot win. */
  let refreshSeq = 0;

  async function refresh(): Promise<void> {
    refreshSeq += 1;
    const seq = refreshSeq;
    loading.value = true;
    try {
      const trimmed = query.value.trim();
      const result = await api.listHosts({ query: trimmed === "" ? null : trimmed });
      if (seq !== refreshSeq) {
        return;
      }
      items.value = result.items;
      error.value = null;
      loaded.value = true;
    } catch (caught) {
      if (seq === refreshSeq) {
        error.value = toDaemonError(caught);
      }
    } finally {
      if (seq === refreshSeq) {
        loading.value = false;
      }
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

  async function create(params: CreateHostParams): Promise<Host> {
    const result = await api.createHost(params);
    await refresh();
    ui.notify("success", `已添加主机「${result.host.name}」`);
    return result.host;
  }

  async function update(params: UpdateHostParams): Promise<Host> {
    const result = await api.updateHost(params);
    await refresh();
    ui.notify("success", "主机已更新");
    return result.host;
  }

  async function remove(hostId: HostId): Promise<void> {
    await api.deleteHost({ hostId });
    await refresh();
    ui.notify("success", "主机已删除");
  }

  /** Creates many hosts with a single refresh and no per-row toasts. */
  async function importMany(
    paramsList: CreateHostParams[],
  ): Promise<{ created: number; failed: number }> {
    let created = 0;
    let failed = 0;
    for (const params of paramsList) {
      try {
        await api.createHost(params);
        created += 1;
      } catch {
        failed += 1;
      }
    }
    await refresh();
    return { created, failed };
  }

  watch(query, () => {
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
    loading,
    error,
    loaded,
    query,
    isEmpty,
    hasFilters,
    grouped,
    ensureLoaded,
    refresh,
    create,
    update,
    remove,
    importMany,
  };
});
