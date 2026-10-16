import { defineStore } from "pinia";
import { reactive, ref, watch } from "vue";

import { api } from "../api/client";
import { toDaemonError, type DaemonError } from "../api/errors";
import type {
  HostConnection,
  HostId,
  HostLogSource,
  HostMonitorSnapshot,
  HostContainerDetails,
  HostProcess,
  HostProcessDetails,
  NotifyChannelId,
  ProcessWatch,
  ProcessWatchId,
  SshSessionId,
} from "../api/generated";
import { daemonErrorMessage } from "../api/errors";
import { watchMatchesDetails } from "../utils/processWatch";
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
  /** Why container names/images are missing from `processes`, when they are. */
  const runtimeNotice = ref<string | null>(null);
  const connections = ref<HostConnection[]>([]);
  const inspectError = ref<DaemonError | null>(null);
  const inspectLoading = ref(false);
  const inspectAsOf = ref<string | null>(null);
  const processDetails = ref<HostProcessDetails | null>(null);
  const processDetailsLoading = ref(false);
  const processDetailsError = ref<DaemonError | null>(null);
  const processDetailsPid = ref<number | null>(null);
  const processDetailsLabel = ref<string | null>(null);
  /** The list row's name, program and image, so the pane has a headline before the inspect lands. */
  const processDetailsName = ref<string | null>(null);
  const processDetailsProgram = ref<string | null>(null);
  const processDetailsImage = ref<string | null>(null);
  /** The container the detail pane is showing or failed to load. */
  const containerDetailsId = ref<string | null>(null);
  const containerDetails = ref<HostContainerDetails | null>(null);
  const containerDetailsLoading = ref(false);
  const containerDetailsError = ref<DaemonError | null>(null);
  const detailPane = ref<"process" | "container" | null>(null);
  const logView = ref<{ source: HostLogSource; target: string; title: string; text: string } | null>(
    null,
  );
  const logLoading = ref(false);
  const logError = ref<string | null>(null);
  const logFollow = ref(true);
  const watches = ref<ProcessWatch[]>([]);
  const watchBusy = ref(false);
  const watchError = ref<string | null>(null);
  let watchesSessionId: SshSessionId | null = null;
  let containerSeq = 0;
  let inspectSeq = 0;
  let logSeq = 0;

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
      runtimeNotice.value = result.runtimeNotice ?? null;
      inspectAsOf.value = new Date().toISOString();
    } catch (caught) {
      inspectError.value = toDaemonError(caught);
    } finally {
      inspectLoading.value = false;
    }
  }

  async function loadWatches(sessionId: SshSessionId): Promise<void> {
    if (watchesSessionId !== sessionId) {
      // Another host's watches must not match a same-named target here.
      watches.value = [];
      watchError.value = null;
      watchesSessionId = sessionId;
    }
    try {
      const result = await api.listProcessWatches({ sessionId, hostId: null });
      if (watchesSessionId === sessionId) {
        watches.value = result.items;
      }
    } catch {
      // Listing watches is advisory; the process table stays usable.
    }
  }

  function watchForDetails(details: HostProcessDetails | null): ProcessWatch | null {
    return watches.value.find((item) => watchMatchesDetails(item, details)) ?? null;
  }

  async function enableWatch(
    sessionId: SshSessionId,
    pid: number,
    channelId: NotifyChannelId,
  ): Promise<boolean> {
    watchBusy.value = true;
    watchError.value = null;
    try {
      await api.watchHostProcess({ sessionId, pid, channelId });
      await loadWatches(sessionId);
      return true;
    } catch (caught) {
      watchError.value = daemonErrorMessage(toDaemonError(caught));
      return false;
    } finally {
      watchBusy.value = false;
    }
  }

  async function disableWatch(sessionId: SshSessionId, watchId: ProcessWatchId): Promise<boolean> {
    watchBusy.value = true;
    watchError.value = null;
    try {
      await api.unwatchHostProcess({ sessionId, watchId });
      await loadWatches(sessionId);
      return true;
    } catch (caught) {
      watchError.value = daemonErrorMessage(toDaemonError(caught));
      return false;
    } finally {
      watchBusy.value = false;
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

  async function inspectProcess(
    sessionId: SshSessionId,
    pid: number,
    label?: string,
    name?: string | null,
    program?: string | null,
    image?: string | null,
  ): Promise<boolean> {
    const seq = ++inspectSeq;
    processDetailsPid.value = pid;
    processDetailsLabel.value = label ?? null;
    processDetailsName.value = name ?? null;
    processDetailsProgram.value = program ?? null;
    processDetailsImage.value = image ?? null;
    processDetailsLoading.value = true;
    processDetailsError.value = null;
    detailPane.value = "process";
    if (processDetails.value?.process.pid !== pid) {
      processDetails.value = null;
    }
    clearLog();
    try {
      const result = await api.inspectHostProcess({ sessionId, pid });
      if (seq !== inspectSeq) {
        return false;
      }
      processDetails.value = result.details;
      processDetailsError.value = null;
      detailPane.value = "process";
      return true;
    } catch (caught) {
      if (seq !== inspectSeq) {
        return false;
      }
      processDetailsError.value = toDaemonError(caught);
      processDetails.value = null;
      return false;
    } finally {
      if (seq === inspectSeq) {
        processDetailsLoading.value = false;
      }
    }
  }

  function clearProcessDetails(): void {
    inspectSeq += 1;
    containerSeq += 1;
    processDetails.value = null;
    processDetailsLoading.value = false;
    processDetailsError.value = null;
    processDetailsPid.value = null;
    processDetailsLabel.value = null;
    processDetailsName.value = null;
    processDetailsProgram.value = null;
    processDetailsImage.value = null;
    clearLog();
    containerDetails.value = null;
    containerDetailsLoading.value = false;
    containerDetailsError.value = null;
    detailPane.value = null;
  }

  function showProcessPane(): void {
    clearLog();
    if (processDetails.value !== null || processDetailsLoading.value || processDetailsError.value) {
      detailPane.value = "process";
    } else {
      clearProcessDetails();
    }
  }

  async function inspectContainer(sessionId: SshSessionId, containerId: string): Promise<boolean> {
    const seq = ++containerSeq;
    containerDetailsId.value = containerId;
    clearLog();
    containerDetailsLoading.value = true;
    containerDetailsError.value = null;
    detailPane.value = "container";
    try {
      const result = await api.inspectHostContainer({ sessionId, containerId });
      if (seq !== containerSeq) {
        return false;
      }
      containerDetails.value = result.details;
      containerDetailsError.value = null;
      return true;
    } catch (caught) {
      if (seq !== containerSeq) {
        return false;
      }
      containerDetailsError.value = toDaemonError(caught);
      containerDetails.value = null;
      return false;
    } finally {
      if (seq === containerSeq) {
        containerDetailsLoading.value = false;
      }
    }
  }

  /** Re-runs the process inspect that just failed (the pane's 重试). */
  function retryProcessDetails(sessionId: SshSessionId): Promise<boolean> {
    const pid = processDetailsPid.value;
    if (pid === null) {
      return Promise.resolve(false);
    }
    return inspectProcess(
      sessionId,
      pid,
      processDetailsLabel.value ?? undefined,
      processDetailsName.value,
      processDetailsProgram.value,
      processDetailsImage.value,
    );
  }

  /** Re-runs the container inspect that just failed. */
  function retryContainerDetails(sessionId: SshSessionId): Promise<boolean> {
    const containerId = containerDetailsId.value;
    return containerId === null ? Promise.resolve(false) : inspectContainer(sessionId, containerId);
  }

  async function restartContainer(sessionId: SshSessionId, containerId: string): Promise<boolean> {
    try {
      await api.restartHostContainer({ sessionId, containerId });
      await loadProcesses(sessionId);
      if (detailPane.value === "container") {
        await inspectContainer(sessionId, containerId);
      }
      return true;
    } catch (caught) {
      containerDetailsError.value = toDaemonError(caught);
      return false;
    }
  }

  /** Re-reads the open pane after an action, keeping its headline meanwhile. */
  async function reinspectIfOpen(sessionId: SshSessionId, pid: number): Promise<void> {
    if (processDetailsPid.value === pid) {
      await inspectProcess(
        sessionId,
        pid,
        processDetailsLabel.value ?? undefined,
        processDetails.value?.process.name ?? processDetailsName.value,
        processDetails.value?.process.program ?? processDetailsProgram.value,
        processDetails.value?.process.image ?? processDetailsImage.value,
      );
    }
  }

  async function stopProcess(sessionId: SshSessionId, pid: number): Promise<boolean> {
    try {
      await api.stopHostProcess({ sessionId, pid });
      await loadProcesses(sessionId);
      await reinspectIfOpen(sessionId, pid);
      return true;
    } catch (caught) {
      processDetailsError.value = toDaemonError(caught);
      return false;
    }
  }

  async function reloadProcess(sessionId: SshSessionId, pid: number): Promise<boolean> {
    try {
      await api.reloadHostProcess({ sessionId, pid });
      await reinspectIfOpen(sessionId, pid);
      return true;
    } catch (caught) {
      processDetailsError.value = toDaemonError(caught);
      return false;
    }
  }

  async function stopContainer(sessionId: SshSessionId, containerId: string): Promise<boolean> {
    try {
      await api.stopHostContainer({ sessionId, containerId });
      await loadProcesses(sessionId);
      if (detailPane.value === "container") {
        await inspectContainer(sessionId, containerId);
      }
      return true;
    } catch (caught) {
      containerDetailsError.value = toDaemonError(caught);
      return false;
    }
  }

  async function openLog(
    sessionId: SshSessionId,
    source: HostLogSource,
    target: string,
    title: string,
  ): Promise<boolean> {
    const seq = ++logSeq;
    const same =
      logView.value?.source === source && logView.value?.target === target;
    logView.value = { source, target, title, text: same ? logView.value?.text ?? "" : "" };
    if (!same) {
      logFollow.value = true;
    }
    logLoading.value = true;
    logError.value = null;
    try {
      const result = await api.tailHostLog({ sessionId, source, target, lines: 200 });
      if (seq !== logSeq) {
        return false;
      }
      logView.value = { source, target, title, text: result.text };
      return true;
    } catch (caught) {
      if (seq !== logSeq) {
        return false;
      }
      logError.value = daemonErrorMessage(toDaemonError(caught));
      return false;
    } finally {
      if (seq === logSeq) {
        logLoading.value = false;
      }
    }
  }

  async function refreshLog(sessionId: SshSessionId): Promise<void> {
    const current = logView.value;
    if (current === null) {
      return;
    }
    await openLog(sessionId, current.source, current.target, current.title);
  }

  function clearLog(): void {
    logSeq += 1;
    logView.value = null;
    logLoading.value = false;
    logError.value = null;
    logFollow.value = true;
  }

  function setLogFollow(value: boolean): void {
    logFollow.value = value;
  }

  async function restartProcess(sessionId: SshSessionId, pid: number): Promise<boolean> {
    try {
      await api.restartHostProcess({ sessionId, pid });
      await loadProcesses(sessionId);
      await reinspectIfOpen(sessionId, pid);
      return true;
    } catch (caught) {
      processDetailsError.value = toDaemonError(caught);
      return false;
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
    if (watchesSessionId === sessionId) {
      watches.value = [];
      watchError.value = null;
      watchesSessionId = null;
    }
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
    runtimeNotice,
    connections,
    inspectError,
    inspectLoading,
    inspectAsOf,
    processDetails,
    processDetailsLoading,
    processDetailsError,
    processDetailsPid,
    processDetailsLabel,
    processDetailsName,
    processDetailsProgram,
    processDetailsImage,
    containerDetailsId,
    retryProcessDetails,
    retryContainerDetails,
    inspectProcess,
    restartProcess,
    stopProcess,
    reloadProcess,
    stopContainer,
    logView,
    logLoading,
    logError,
    logFollow,
    openLog,
    refreshLog,
    clearLog,
    setLogFollow,
    clearProcessDetails,
    showProcessPane,
    inspectContainer,
    restartContainer,
    containerDetails,
    containerDetailsLoading,
    containerDetailsError,
    detailPane,
    loadProcesses,
    loadConnections,
    loadWatches,
    watches,
    watchBusy,
    watchError,
    watchForDetails,
    enableWatch,
    disableWatch,
    killProcess,
    forget,
  };
});
