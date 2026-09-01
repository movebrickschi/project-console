import { defineStore } from "pinia";
import { reactive, ref, watch } from "vue";

import { api } from "../api/client";
import { toDaemonError, type DaemonError } from "../api/errors";
import type {
  HostConnection,
  HostId,
  HostMonitorSnapshot,
  HostProcess,
  SshSessionId,
} from "../api/generated";
import { emptySeries, pushSample, type MonitorSeries } from "../utils/hostMonitor";
import { useConnectionStore } from "./connection";

const NIC_STORAGE_PREFIX = "pc.monitor.nics.";

function readNics(hostId: HostId): string[] | null {
  try {
    const raw = window.localStorage.getItem(`${NIC_STORAGE_PREFIX}${hostId}`);
    if (raw === null) {
      return null;
    }
    const parsed: unknown = JSON.parse(raw);
    return Array.isArray(parsed) ? parsed.filter((item): item is string => typeof item === "string") : null;
  } catch {
    return null;
  }
}

function writeNics(hostId: HostId, names: string[]): void {
  window.localStorage.setItem(`${NIC_STORAGE_PREFIX}${hostId}`, JSON.stringify(names));
}

/**
 * Live host monitor snapshots keyed by SSH session. History for sparklines
 * lives only in the GUI; the daemon sends the current sample each second.
 */
export const useHostMonitorStore = defineStore("hostMonitor", () => {
  const connection = useConnectionStore();

  const snapshots = reactive(new Map<SshSessionId, HostMonitorSnapshot>());
  const series = reactive(new Map<SshSessionId, MonitorSeries>());
  const selectedNics = reactive(new Map<HostId, string[]>());
  const processes = ref<HostProcess[]>([]);
  const connections = ref<HostConnection[]>([]);
  const inspectError = ref<DaemonError | null>(null);
  const inspectLoading = ref(false);
  const inspectAsOf = ref<string | null>(null);

  function applySnapshot(snapshot: HostMonitorSnapshot): void {
    snapshots.set(snapshot.sessionId, snapshot);
    const previous = series.get(snapshot.sessionId) ?? emptySeries();
    const corePercents: number[] = [];
    for (const core of snapshot.cpuCoreUsage) {
      while (corePercents.length <= core.index) {
        corePercents.push(0);
      }
      corePercents[core.index] = core.percentMilli / 1_000;
    }
    series.set(
      snapshot.sessionId,
      pushSample(
        previous,
        snapshot.cpuPercentMilli,
        snapshot.memUsedBytes,
        snapshot.nics,
        snapshot.memTotalBytes,
        corePercents,
      ),
    );
    if (!selectedNics.has(snapshot.hostId)) {
      const stored = readNics(snapshot.hostId);
      if (stored !== null) {
        selectedNics.set(snapshot.hostId, stored);
      }
    }
  }

  function snapshotOf(sessionId: SshSessionId): HostMonitorSnapshot | null {
    return snapshots.get(sessionId) ?? null;
  }

  function seriesOf(sessionId: SshSessionId): MonitorSeries {
    return series.get(sessionId) ?? emptySeries();
  }

  function nicsOf(hostId: HostId, available: string[], fallback: string[] = available): string[] {
    const selected = selectedNics.get(hostId);
    if (selected === undefined || selected.length === 0) {
      return fallback;
    }
    const stillThere = selected.filter((name) => available.includes(name));
    return stillThere.length > 0 ? stillThere : fallback;
  }

  function setNics(hostId: HostId, names: string[]): void {
    selectedNics.set(hostId, names);
    writeNics(hostId, names);
  }

  async function refresh(sessionId: SshSessionId): Promise<void> {
    try {
      const result = await api.getHostMonitor({ sessionId });
      if (result.snapshot !== null) {
        applySnapshot(result.snapshot);
      }
    } catch {
      // The panel stays on the last sample; the next event will catch up.
    }
  }

  async function loadProcesses(sessionId: SshSessionId): Promise<void> {
    inspectLoading.value = true;
    inspectError.value = null;
    try {
      const result = await api.listHostProcesses({ sessionId });
      processes.value = result.items;
      inspectAsOf.value = new Date().toISOString();
    } catch (caught) {
      inspectError.value = toDaemonError(caught);
    } finally {
      inspectLoading.value = false;
    }
  }

  async function loadConnections(sessionId: SshSessionId): Promise<void> {
    inspectLoading.value = true;
    inspectError.value = null;
    try {
      const result = await api.listHostConnections({ sessionId });
      connections.value = result.items;
    } catch (caught) {
      inspectError.value = toDaemonError(caught);
    } finally {
      inspectLoading.value = false;
    }
  }

  async function killProcess(sessionId: SshSessionId, pid: number, signal?: string): Promise<boolean> {
    try {
      await api.killHostProcess({ sessionId, pid, signal: signal ?? null });
      await loadProcesses(sessionId);
      return true;
    } catch (caught) {
      inspectError.value = toDaemonError(caught);
      return false;
    }
  }

  function forget(sessionId: SshSessionId): void {
    snapshots.delete(sessionId);
    series.delete(sessionId);
  }

  connection.addEventListener((notification) => {
    if (notification.type === "ssh.monitor_updated") {
      applySnapshot(notification.payload.snapshot);
    }
  });

  watch(
    () => connection.sessionEpoch,
    () => {
      snapshots.clear();
      series.clear();
    },
  );

  return {
    snapshotOf,
    seriesOf,
    nicsOf,
    setNics,
    refresh,
    processes,
    connections,
    inspectError,
    inspectLoading,
    inspectAsOf,
    loadProcesses,
    loadConnections,
    killProcess,
    forget,
  };
});
