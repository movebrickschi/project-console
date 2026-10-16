import { defineStore } from "pinia";
import { ref, watch } from "vue";

import { api } from "../api/client";
import { toDaemonError, type DaemonError } from "../api/errors";
import type { CommandId, ProjectId, Run, RunId, RunState } from "../api/generated";
import { useCommandsStore } from "./commands";
import { useConnectionStore } from "./connection";
import { useUiStore } from "./ui";

const HISTORY_PER_COMMAND = 20;
const LIST_LIMIT = 500;

const ACTIVE_STATES: readonly RunState[] = ["starting", "running", "stopping", "restarting"];

/** A lifecycle request that is in flight against the daemon. */
export type RunAction = "start" | "stop" | "restart";

/** True while a run can still own an OS process. */
export function isActiveRun(run: Run | null): boolean {
  return run !== null && ACTIVE_STATES.includes(run.state);
}

/** `exited` covers a clean finish and a forced stop alike, so only the code
 * tells them apart. */
export function runSucceeded(run: Run): boolean {
  return run.state === "exited" && run.exitCode === 0;
}

/**
 * A run that is over and did not end cleanly. This is deliberately wider than
 * `state === "failed"`: a build that exits 1 has failed as far as anyone
 * reading the list is concerned, and so has one that was killed part way.
 */
export function runFailed(run: Run): boolean {
  return !isActiveRun(run) && !runSucceeded(run);
}

const STATE_LABELS: Record<RunState, string> = {
  starting: "启动中",
  running: "运行中",
  stopping: "停止中",
  restarting: "重启中",
  exited: "已退出",
  failed: "失败",
};

/**
 * How a run is named wherever it is listed, so the badge and the run picker
 * beside it never describe the same run in two different ways.
 *
 * `exited` is the state name, not a verdict: a build that produced its
 * installers reads as "已退出 · 0" and looks like it quit on the way. Name the
 * outcome instead, and leave the code to the states where it still matters —
 * it is what separates a build that worked from one that did not.
 */
export function runOutcomeLabel(run: Run | null): string {
  if (run === null) {
    return "未运行";
  }
  if (runSucceeded(run)) {
    return "已完成";
  }
  const state = STATE_LABELS[run.state];
  return run.exitCode === null ? state : `${state} · ${run.exitCode}`;
}

/** Run history and lifecycle controls, grouped by command. */
interface OutcomeBatch {
  total: number;
  remaining: Set<string>;
  failed: number;
  sealed: boolean;
}

export const useRunsStore = defineStore("runs", () => {
  const ui = useUiStore();
  const connection = useConnectionStore();
  const commands = useCommandsStore();

  const byCommand = ref<Record<string, Run[]>>({});
  const pending = ref<Record<string, RunAction | null>>({});
  const loadedProjects = ref<string[]>([]);
  const error = ref<DaemonError | null>(null);
  const loading = ref(false);
  let outcomeBatch: OutcomeBatch | null = null;

  function history(commandId: CommandId): Run[] {
    return byCommand.value[commandId] ?? [];
  }

  function latest(commandId: CommandId): Run | null {
    return history(commandId)[0] ?? null;
  }

  function active(commandId: CommandId): Run | null {
    const run = history(commandId).find((candidate) => isActiveRun(candidate));
    return run ?? null;
  }

  /** Which request a command is waiting on, so a control can say so. */
  function pendingAction(commandId: CommandId): RunAction | null {
    return pending.value[commandId] ?? null;
  }

  function isPending(commandId: CommandId): boolean {
    return pendingAction(commandId) !== null;
  }

  function upsert(run: Run): void {
    const existing = history(run.commandId).filter((candidate) => candidate.id !== run.id);
    const next = [run, ...existing];
    next.sort((left, right) => right.startedAt.localeCompare(left.startedAt));
    byCommand.value[run.commandId] = next.slice(0, HISTORY_PER_COMMAND);
  }

  async function loadForProject(projectId: ProjectId): Promise<void> {
    loading.value = true;
    try {
      const result = await api.listRuns({
        projectId,
        commandId: null,
        activeOnly: false,
        limit: LIST_LIMIT,
      });
      const grouped: Record<string, Run[]> = {};
      for (const run of result.items) {
        const bucket = grouped[run.commandId] ?? [];
        bucket.push(run);
        grouped[run.commandId] = bucket;
      }
      for (const [commandId, runs] of Object.entries(grouped)) {
        runs.sort((left, right) => right.startedAt.localeCompare(left.startedAt));
        grouped[commandId] = runs.slice(0, HISTORY_PER_COMMAND);
      }
      byCommand.value = { ...byCommand.value, ...grouped };
      if (!loadedProjects.value.includes(projectId)) {
        loadedProjects.value = [...loadedProjects.value, projectId];
      }
      error.value = null;
    } catch (caught) {
      error.value = toDaemonError(caught);
    } finally {
      loading.value = false;
    }
  }

  /**
   * Reads one command's own history.
   *
   * The project-wide read above shares a single budget of the newest runs
   * across every command in it, so one command that restarts in a loop can
   * fill that budget and leave its quiet neighbours looking like they have
   * never run. Asking for a command by name is the only way to be sure its
   * history is its own.
   */
  async function loadForCommand(commandId: CommandId): Promise<void> {
    try {
      const result = await api.listRuns({
        projectId: null,
        commandId,
        activeOnly: false,
        limit: HISTORY_PER_COMMAND,
      });
      const items = [...result.items].sort((left, right) =>
        right.startedAt.localeCompare(left.startedAt),
      );
      byCommand.value = { ...byCommand.value, [commandId]: items };
      error.value = null;
    } catch (caught) {
      error.value = toDaemonError(caught);
    }
  }

  async function refreshRun(runId: RunId): Promise<Run | null> {
    try {
      const result = await api.getRun({ runId });
      upsert(result.run);
      return result.run;
    } catch (caught) {
      error.value = toDaemonError(caught);
      return null;
    }
  }

  async function guard<T>(
    commandId: CommandId,
    action: RunAction,
    request: () => Promise<T>,
  ): Promise<T> {
    pending.value[commandId] = action;
    try {
      return await request();
    } finally {
      pending.value[commandId] = null;
    }
  }

  function commandLabel(commandId: CommandId): string {
    return commands.find(commandId)?.name ?? "命令";
  }

  function operatorEndedTheRun(run: Run, previous: Run | undefined): boolean {
    const action = pendingAction(run.commandId);
    if (action === "stop" || action === "restart") {
      return true;
    }
    if (previous?.state === "stopping" || previous?.state === "restarting") {
      return true;
    }
    const reason = run.terminationReason ?? "";
    return (
      reason === "stop requested" ||
      reason === "daemon shutdown requested" ||
      reason === "explicit restart requested"
    );
  }

  function announceFinished(run: Run): void {
    const name = commandLabel(run.commandId);
    if (runSucceeded(run)) {
      ui.announceSuccess(`「${name}」已完成`);
      return;
    }
    const detail =
      run.exitCode !== null
        ? `退出码 ${run.exitCode}`
        : (run.terminationReason ?? undefined);
    ui.announceFailure(`「${name}」执行失败`, detail);
  }

  /**
   * Groups the next `start` calls so one OS toast fires when every command
   * in the sweep has actually exited, not when the process is merely spawned.
   */
  function beginOutcomeBatch(): void {
    outcomeBatch = { total: 0, remaining: new Set(), failed: 0, sealed: false };
  }

  function sealOutcomeBatch(): void {
    if (outcomeBatch === null) {
      return;
    }
    outcomeBatch.sealed = true;
    settleOutcomeBatch();
  }

  function rememberStarted(commandId: CommandId): void {
    if (outcomeBatch === null || outcomeBatch.sealed) {
      return;
    }
    outcomeBatch.remaining.add(commandId);
    outcomeBatch.total += 1;
  }

  function settleOutcomeBatch(): void {
    const batch = outcomeBatch;
    if (batch === null || !batch.sealed || batch.remaining.size > 0) {
      return;
    }
    const { total, failed } = batch;
    outcomeBatch = null;
    if (total <= 1) {
      return;
    }
    if (failed === 0) {
      ui.announceSuccess(`${total} 条命令已全部完成`);
      return;
    }
    ui.announceFailure(`${total} 条命令已结束`, `${failed} 条失败`);
  }

  function onRunFinished(run: Run): void {
    const batch = outcomeBatch;
    if (batch !== null && batch.remaining.has(run.commandId)) {
      batch.remaining.delete(run.commandId);
      if (!runSucceeded(run)) {
        batch.failed += 1;
      }
      const suppressIndividual = batch.total > 1;
      settleOutcomeBatch();
      if (!suppressIndividual) {
        announceFinished(run);
      }
      return;
    }
    announceFinished(run);
  }

  function becameFinished(previous: Run | undefined, run: Run): boolean {
    return previous !== undefined && isActiveRun(previous) && !isActiveRun(run);
  }

  function applyRun(run: Run, announce: boolean): void {
    const previous = history(run.commandId).find((candidate) => candidate.id === run.id);
    upsert(run);
    if (!announce || !becameFinished(previous, run)) {
      return;
    }
    if (operatorEndedTheRun(run, previous)) {
      // Not announced, but it still has to leave a pending sweep, or that
      // sweep's summary toast would wait forever for it.
      if (outcomeBatch?.remaining.delete(run.commandId) === true) {
        settleOutcomeBatch();
      }
      return;
    }
    onRunFinished(run);
  }

  async function start(commandId: CommandId): Promise<Run> {
    return guard(commandId, "start", async () => {
      const result = await api.startRun({ commandId });
      rememberStarted(commandId);
      upsert(result.run);
      if (!isActiveRun(result.run)) {
        onRunFinished(result.run);
      } else {
        ui.notify("success", "已启动");
      }
      return result.run;
    });
  }

  async function stop(commandId: CommandId, runId: RunId, force: boolean): Promise<Run> {
    return guard(commandId, "stop", async () => {
      const result = await api.stopRun({ runId, force });
      upsert(result.run);
      ui.notify("success", force ? "已强制停止" : "已停止");
      return result.run;
    });
  }

  async function restart(commandId: CommandId): Promise<Run> {
    return guard(commandId, "restart", async () => {
      const result = await api.restartRun({ commandId });
      upsert(result.run);
      ui.notify("success", "已重启");
      return result.run;
    });
  }

  connection.addEventListener((notification) => {
    if (notification.type === "run.status_changed") {
      applyRun(notification.payload.run, true);
    }
  });

  watch(
    () => connection.sessionEpoch,
    () => {
      for (const projectId of loadedProjects.value) {
        void loadForProject(projectId);
      }
    },
  );

  return {
    byCommand,
    loading,
    error,
    history,
    latest,
    active,
    pendingAction,
    isPending,
    loadForProject,
    loadForCommand,
    refreshRun,
    start,
    stop,
    restart,
    beginOutcomeBatch,
    sealOutcomeBatch,
  };
});
