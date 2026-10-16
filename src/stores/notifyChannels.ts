import { defineStore } from "pinia";
import { computed, ref, watch } from "vue";

import { api } from "../api/client";
import { toDaemonError, type DaemonError } from "../api/errors";
import type {
  CreateNotifyChannelParams,
  NotifyChannel,
  NotifyChannelId,
  UpdateNotifyChannelParams,
} from "../api/generated";
import { useConnectionStore } from "./connection";

/**
 * Named DingTalk robots that process alerts are delivered to.
 *
 * Channels are shared by the settings page (where they are managed) and the
 * process detail pane (where a watch picks one), so both read the same list.
 */
export const useNotifyChannelsStore = defineStore("notifyChannels", () => {
  const connection = useConnectionStore();

  const items = ref<NotifyChannel[]>([]);
  const loading = ref(false);
  const error = ref<DaemonError | null>(null);
  const loaded = ref(false);

  const byId = computed(() => new Map(items.value.map((channel) => [channel.id, channel])));

  function nameOf(channelId: NotifyChannelId): string | null {
    return byId.value.get(channelId)?.name ?? null;
  }

  async function refresh(): Promise<void> {
    loading.value = true;
    try {
      const result = await api.listNotifyChannels();
      items.value = result.items;
      error.value = null;
      loaded.value = true;
    } catch (caught) {
      error.value = toDaemonError(caught);
    } finally {
      loading.value = false;
    }
  }

  let loadFlight: Promise<void> | null = null;

  /** A second caller waits for the load in flight instead of returning early to an empty list. */
  async function ensureLoaded(): Promise<void> {
    if (loaded.value) {
      return;
    }
    if (loadFlight === null) {
      loadFlight = refresh().finally(() => {
        loadFlight = null;
      });
    }
    await loadFlight;
  }

  async function create(params: CreateNotifyChannelParams): Promise<NotifyChannel> {
    const result = await api.createNotifyChannel(params);
    await refresh();
    return result.channel;
  }

  async function update(params: UpdateNotifyChannelParams): Promise<NotifyChannel> {
    const result = await api.updateNotifyChannel(params);
    await refresh();
    return result.channel;
  }

  async function remove(channelId: NotifyChannelId): Promise<void> {
    await api.deleteNotifyChannel({ channelId });
    await refresh();
  }

  watch(
    () => connection.sessionEpoch,
    (epoch) => {
      if (epoch === 0 || !loaded.value) {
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
    nameOf,
    refresh,
    ensureLoaded,
    create,
    update,
    remove,
  };
});
