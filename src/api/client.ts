import { invoke } from "@tauri-apps/api/core";

import { ErrorCode } from "./generated";
import type {
  AckResult,
  ArchiveProjectParams,
  CommandResult,
  ConnectionStatus,
  CreateCommandParams,
  CreateProjectParams,
  DeleteCommandParams,
  DeleteProjectParams,
  DeleteResult,
  DetectCommandsParams,
  DetectCommandsResult,
  GetProjectParams,
  GetRunParams,
  ListCommandsParams,
  ListCommandsResult,
  ListProjectsParams,
  ListProjectsResult,
  ListRunsParams,
  ListRunsResult,
  ProjectResult,
  ReorderCommandsParams,
  RestartRunParams,
  RpcMethod,
  RunResult,
  SetProjectPinnedParams,
  SettingsResult,
  StartRunParams,
  StopRunParams,
  SubscribeParams,
  SubscribeResult,
  SystemInfoResult,
  TailLogsParams,
  TailLogsResult,
  UnsubscribeParams,
  UpdateCommandParams,
  UpdateProjectParams,
  UpdateSettingsParams,
} from "./generated";
import { toDaemonError } from "./errors";

/** True when the page runs inside the Tauri desktop host. */
export function isDesktopHost(): boolean {
  return typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
}

function hostUnavailable(): never {
  throw {
    code: ErrorCode.ServerUnavailable,
    message: "桌面宿主不可用：请通过项目控制台应用打开此界面。",
  };
}

/**
 * Performs one daemon RPC through the desktop host.
 *
 * The host revalidates the method name and owns the session credential, so the
 * WebView can never reach the handshake.
 */
export async function rpc<TResult>(method: RpcMethod, params: unknown = {}): Promise<TResult> {
  if (!isDesktopHost()) {
    hostUnavailable();
  }
  try {
    return await invoke<TResult>("daemon_call", { method, params });
  } catch (error) {
    throw toDaemonError(error);
  }
}

/** Reads the current connection status without touching the daemon. */
export async function fetchConnectionStatus(): Promise<ConnectionStatus> {
  if (!isDesktopHost()) {
    return {
      state: "unavailable",
      attempt: 0,
      protocolVersion: null,
      daemonVersion: null,
      sessionId: null,
      daemonPid: null,
      incompatible: false,
      message: "桌面宿主不可用",
    };
  }
  try {
    return await invoke<ConnectionStatus>("daemon_status");
  } catch (error) {
    throw toDaemonError(error);
  }
}

/** Why the host could not write the login entry. */
export interface AutostartFailure {
  message: string;
  /** True when the platform has no implementation, not a transient failure. */
  unsupported: boolean;
}

function toAutostartFailure(error: unknown): AutostartFailure {
  if (typeof error === "object" && error !== null && "message" in error) {
    const failure = error as { message: unknown; unsupported?: unknown };
    return {
      message: String(failure.message),
      unsupported: failure.unsupported === true,
    };
  }
  return { message: String(error), unsupported: false };
}

/**
 * Registers or removes the OS login entry for the desktop app.
 *
 * The daemon persists the preference, but only the app knows its own path, so
 * the entry itself is written here.
 */
export async function setLaunchAtLogin(enabled: boolean): Promise<void> {
  if (!isDesktopHost()) {
    return;
  }
  try {
    await invoke("set_launch_at_login", { enabled });
  } catch (error) {
    throw toAutostartFailure(error);
  }
}

/** Reads whether a login entry pointing at this app exists. */
export async function launchAtLoginEnabled(): Promise<boolean> {
  if (!isDesktopHost()) {
    return false;
  }
  try {
    return await invoke<boolean>("launch_at_login_enabled");
  } catch (error) {
    throw toAutostartFailure(error);
  }
}

/** Where the host should open a project's directory. */
export type ProjectLocationTarget = "fileManager" | "terminal";

/**
 * Opens a registered project's directory.
 *
 * Only the project id crosses the bridge; the host resolves the path through
 * the daemon, so the WebView cannot point this at somewhere arbitrary.
 */
export async function openProjectLocation(
  projectId: string,
  target: ProjectLocationTarget,
): Promise<void> {
  if (!isDesktopHost()) {
    hostUnavailable();
  }
  try {
    await invoke("open_project_location", { projectId, target });
  } catch (error) {
    throw toDaemonError(error);
  }
}

/** Asks the host to retry discovery and connection immediately. */
export async function requestReconnect(): Promise<void> {
  if (!isDesktopHost()) {
    return;
  }
  try {
    await invoke("daemon_reconnect");
  } catch (error) {
    throw toDaemonError(error);
  }
}

/** Typed wrappers over every protocol method the GUI is allowed to call. */
export const api = {
  systemInfo: () => rpc<SystemInfoResult>("system.info"),
  shutdownDaemon: (force: boolean) => rpc<AckResult>("system.shutdown", { force }),

  listProjects: (params: ListProjectsParams) => rpc<ListProjectsResult>("projects.list", params),
  getProject: (params: GetProjectParams) => rpc<ProjectResult>("projects.get", params),
  createProject: (params: CreateProjectParams) => rpc<ProjectResult>("projects.create", params),
  updateProject: (params: UpdateProjectParams) => rpc<ProjectResult>("projects.update", params),
  archiveProject: (params: ArchiveProjectParams) => rpc<ProjectResult>("projects.archive", params),
  restoreProject: (params: ArchiveProjectParams) => rpc<ProjectResult>("projects.restore", params),
  setProjectPinned: (params: SetProjectPinnedParams) =>
    rpc<ProjectResult>("projects.setPinned", params),
  deleteProject: (params: DeleteProjectParams) => rpc<DeleteResult>("projects.delete", params),

  listCommands: (params: ListCommandsParams) => rpc<ListCommandsResult>("commands.list", params),
  createCommand: (params: CreateCommandParams) => rpc<CommandResult>("commands.create", params),
  updateCommand: (params: UpdateCommandParams) => rpc<CommandResult>("commands.update", params),
  deleteCommand: (params: DeleteCommandParams) => rpc<DeleteResult>("commands.delete", params),
  reorderCommands: (params: ReorderCommandsParams) => rpc<AckResult>("commands.reorder", params),
  detectCommands: (params: DetectCommandsParams) =>
    rpc<DetectCommandsResult>("commands.detect", params),

  listRuns: (params: ListRunsParams) => rpc<ListRunsResult>("runs.list", params),
  getRun: (params: GetRunParams) => rpc<RunResult>("runs.get", params),
  startRun: (params: StartRunParams) => rpc<RunResult>("runs.start", params),
  stopRun: (params: StopRunParams) => rpc<RunResult>("runs.stop", params),
  restartRun: (params: RestartRunParams) => rpc<RunResult>("runs.restart", params),

  tailLogs: (params: TailLogsParams) => rpc<TailLogsResult>("logs.tail", params),

  subscribe: (params: SubscribeParams) => rpc<SubscribeResult>("events.subscribe", params),
  unsubscribe: (params: UnsubscribeParams) => rpc<AckResult>("events.unsubscribe", params),

  getSettings: () => rpc<SettingsResult>("settings.get"),
  updateSettings: (params: UpdateSettingsParams) => rpc<SettingsResult>("settings.update", params),
};
