import type {
  Command,
  ConnectionStatus,
  DaemonHealth,
  DaemonInfo,
  Project,
  Run,
  Settings,
} from "../api/generated";
import { isSensitiveKey } from "./format";

/** One command entry in a diagnostics report. Environment values are omitted. */
export interface CommandDiagnostics {
  id: string;
  projectId: string;
  name: string;
  program: string;
  argumentCount: number;
  cwd: string | null;
  executionMode: string;
  autostart: boolean;
  restartPolicy: string;
  stopTimeoutMs: number;
  /** Variable names only; values are never exported. */
  envKeys: { name: string; sensitive: boolean }[];
}

export interface DiagnosticsReport {
  generatedAt: string;
  appVersion: string;
  platform: string;
  connection: {
    state: string;
    attempt: number;
    protocolVersion: number | null;
    daemonVersion: string | null;
    daemonPid: number | null;
    incompatible: boolean;
    message: string | null;
  };
  daemon: {
    version: string;
    protocolVersion: number;
    pid: number;
    startedAt: string;
    uptimeMs: number;
    databasePath: string;
    logDirectory: string;
    health: string | null;
    healthMessage: string | null;
  } | null;
  settings: Settings | null;
  /** How many DingTalk channels exist; `null` when the list was never read. */
  notifyChannelCount: number | null;
  totals: {
    projects: number;
    archivedProjects: number;
    commands: number;
    runs: number;
    activeRuns: number;
  };
  projects: {
    id: string;
    name: string;
    rootPath: string;
    archived: boolean;
    tagCount: number;
    isGitRepository: boolean;
  }[];
  commands: CommandDiagnostics[];
  runs: {
    id: string;
    commandId: string;
    state: string;
    startedAt: string;
    endedAt: string | null;
    exitCode: number | null;
    restartAttempt: number;
    terminationReason: string | null;
  }[];
}

export interface DiagnosticsInput {
  appVersion: string;
  platform: string;
  status: ConnectionStatus;
  info: DaemonInfo | null;
  health: DaemonHealth | null;
  settings: Settings | null;
  notifyChannelCount?: number | null;
  projects: Project[];
  commands: Command[];
  runs: Run[];
  generatedAt?: string;
}

const ACTIVE_STATES = new Set(["starting", "running", "stopping", "restarting"]);

/**
 * Builds a support report.
 *
 * The session credential is never available to the WebView, and environment
 * variable values are dropped here so a report can be shared safely.
 */
export function buildDiagnostics(input: DiagnosticsInput): DiagnosticsReport {
  return {
    generatedAt: input.generatedAt ?? new Date().toISOString(),
    appVersion: input.appVersion,
    platform: input.platform,
    connection: {
      state: input.status.state,
      attempt: input.status.attempt,
      protocolVersion: input.status.protocolVersion,
      daemonVersion: input.status.daemonVersion,
      daemonPid: input.status.daemonPid,
      incompatible: input.status.incompatible,
      message: input.status.message,
    },
    daemon:
      input.info === null
        ? null
        : {
            version: input.info.daemonVersion,
            protocolVersion: input.info.protocolVersion,
            pid: input.info.pid,
            startedAt: input.info.startedAt,
            uptimeMs: input.info.uptimeMs,
            databasePath: input.info.databasePath,
            logDirectory: input.info.logDirectory,
            health: input.health?.state ?? null,
            healthMessage: input.health?.message ?? null,
          },
    // Channel names and webhooks stay out: the count is all support needs.
    settings: input.settings,
    notifyChannelCount: input.notifyChannelCount ?? null,
    totals: {
      projects: input.projects.length,
      archivedProjects: input.projects.filter((project) => project.archived).length,
      commands: input.commands.length,
      runs: input.runs.length,
      activeRuns: input.runs.filter((run) => ACTIVE_STATES.has(run.state)).length,
    },
    projects: input.projects.map((project) => ({
      id: project.id,
      name: project.name,
      rootPath: project.rootPath,
      archived: project.archived,
      tagCount: project.tags.length,
      isGitRepository: project.git?.isRepository ?? false,
    })),
    commands: input.commands.map((command) => ({
      id: command.id,
      projectId: command.projectId,
      name: command.name,
      program: command.program,
      argumentCount: command.args.length,
      cwd: command.cwd,
      executionMode: command.executionMode,
      autostart: command.autostart,
      restartPolicy: command.restartPolicy,
      stopTimeoutMs: command.stopTimeoutMs,
      envKeys: Object.keys(command.env).map((name) => ({
        name,
        sensitive: isSensitiveKey(name),
      })),
    })),
    runs: input.runs.map((run) => ({
      id: run.id,
      commandId: run.commandId,
      state: run.state,
      startedAt: run.startedAt,
      endedAt: run.endedAt,
      exitCode: run.exitCode,
      restartAttempt: run.restartAttempt,
      terminationReason: run.terminationReason,
    })),
  };
}

/** Serializes a report for copying or saving. */
export function formatDiagnostics(report: DiagnosticsReport): string {
  return JSON.stringify(report, null, 2);
}
