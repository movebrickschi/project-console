import { invoke } from "@tauri-apps/api/core";

import { ErrorCode } from "./generated";
import type {
  AckResult,
  ArchiveProjectParams,
  AttachShellSessionParams,
  AttachShellSessionResult,
  AttachSshSessionParams,
  AttachSshSessionResult,
  CancelSftpTransferParams,
  ChmodSftpParams,
  CloseSftpSessionParams,
  CloseShellSessionParams,
  CloseSshSessionParams,
  CommandResult,
  ConnectionStatus,
  CreateCommandParams,
  CreateHostParams,
  CreateSftpEntryParams,
  CreateNotifyChannelParams,
  CreateProjectParams,
  DeleteCommandParams,
  DeleteHostParams,
  DeleteNotifyChannelParams,
  DeleteProjectParams,
  DeleteResult,
  DeleteSftpEntryParams,
  ClearTerminalHistoryParams,
  DetectCommandsParams,
  DetectCommandsResult,
  DownloadSftpFileParams,
  ForgetHostKeyParams,
  ForgetHostKeyResult,
  GetHostMonitorParams,
  HostMonitorResult,
  HostContainerDetailsResult,
  HostProcessDetailsResult,
  InspectHostContainerParams,
  InspectHostProcessParams,
  GetProjectParams,
  GetRunParams,
  HostResult,
  KillHostProcessParams,
  ListCommandsParams,
  ListCommandsResult,
  ListHostConnectionsParams,
  ListHostConnectionsResult,
  ListHostPathsParams,
  ListHostPathsResult,
  ListHostProcessesParams,
  ListHostProcessesResult,
  ListProcessWatchesParams,
  ListProcessWatchesResult,
  ListHostsParams,
  ListHostsResult,
  ListNotifyChannelsResult,
  ListProjectsParams,
  ListProjectsResult,
  ListRunsParams,
  ListRunsResult,
  ListSftpDirectoryParams,
  ListSftpDirectoryResult,
  ListSftpSessionsResult,
  ListShellSessionsResult,
  ListSshSessionsResult,
  ListTerminalHistoryParams,
  ListTerminalHistoryResult,
  NotifyChannelResult,
  OpenSftpSessionParams,
  OpenShellSessionParams,
  OpenSshSessionParams,
  PackDownloadSftpParams,
  PackUploadSftpParams,
  ProcessWatchResult,
  ProjectResult,
  ReadSftpFileParams,
  ReadSftpFileResult,
  RecordTerminalHistoryParams,
  RealpathSftpParams,
  RealpathSftpResult,
  RenameSftpParams,
  RenameShellSessionParams,
  ReorderCommandsParams,
  ResizeShellSessionParams,
  ResizeSshSessionParams,
  RestartRunParams,
  RevealHostSecretParams,
  RevealHostSecretResult,
  RpcMethod,
  RunResult,
  SetProjectPinnedParams,
  SettingsResult,
  SftpSessionResult,
  SftpTransferResult,
  ShellSessionResult,
  SshSessionResult,
  StartRunParams,
  StopRunParams,
  SubscribeParams,
  SubscribeResult,
  SystemInfoResult,
  TailHostLogParams,
  TailHostLogResult,
  TailLogsParams,
  TailLogsResult,
  TerminalHistoryResult,
  UnwatchHostProcessParams,
  UnsubscribeParams,
  WatchHostProcessParams,
  UpdateCommandParams,
  UpdateHostParams,
  UpdateNotifyChannelParams,
  UpdateProjectParams,
  UpdateSettingsParams,
  UploadSftpFileParams,
  WriteSftpFileParams,
  WriteSftpFileResult,
  WriteShellSessionParams,
  WriteSshSessionParams,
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

/**
 * Opens a registered project's directory in the file manager.
 *
 * Only the project id crosses the bridge; the host resolves the path through
 * the daemon, so the WebView cannot point this at somewhere arbitrary.
 */
export async function openProjectDirectory(projectId: string): Promise<void> {
  if (!isDesktopHost()) {
    hostUnavailable();
  }
  try {
    await invoke("open_project_directory", { projectId });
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

  listHosts: (params: ListHostsParams) => rpc<ListHostsResult>("hosts.list", params),
  createHost: (params: CreateHostParams) => rpc<HostResult>("hosts.create", params),
  updateHost: (params: UpdateHostParams) => rpc<HostResult>("hosts.update", params),
  deleteHost: (params: DeleteHostParams) => rpc<DeleteResult>("hosts.delete", params),
  forgetHostKey: (params: ForgetHostKeyParams) =>
    rpc<ForgetHostKeyResult>("hosts.forgetKey", params),
  revealHostSecret: (params: RevealHostSecretParams) =>
    rpc<RevealHostSecretResult>("hosts.revealSecret", params),

  openSshSession: (params: OpenSshSessionParams) => rpc<SshSessionResult>("ssh.open", params),
  writeSshSession: (params: WriteSshSessionParams) => rpc<AckResult>("ssh.write", params),
  resizeSshSession: (params: ResizeSshSessionParams) => rpc<AckResult>("ssh.resize", params),
  closeSshSession: (params: CloseSshSessionParams) => rpc<AckResult>("ssh.close", params),
  listSshSessions: () => rpc<ListSshSessionsResult>("ssh.list"),
  attachSshSession: (params: AttachSshSessionParams) =>
    rpc<AttachSshSessionResult>("ssh.attach", params),
  getHostMonitor: (params: GetHostMonitorParams) => rpc<HostMonitorResult>("ssh.monitor", params),
  listHostProcesses: (params: ListHostProcessesParams) =>
    rpc<ListHostProcessesResult>("ssh.processes", params),
  listHostConnections: (params: ListHostConnectionsParams) =>
    rpc<ListHostConnectionsResult>("ssh.connections", params),
  killHostProcess: (params: KillHostProcessParams) => rpc<AckResult>("ssh.killProcess", params),
  inspectHostProcess: (params: InspectHostProcessParams) =>
    rpc<HostProcessDetailsResult>("ssh.processInspect", params),
  restartHostProcess: (params: InspectHostProcessParams) =>
    rpc<AckResult>("ssh.processRestart", params),
  inspectHostContainer: (params: InspectHostContainerParams) =>
    rpc<HostContainerDetailsResult>("ssh.containerInspect", params),
  restartHostContainer: (params: InspectHostContainerParams) =>
    rpc<AckResult>("ssh.containerRestart", params),
  stopHostProcess: (params: InspectHostProcessParams) => rpc<AckResult>("ssh.processStop", params),
  reloadHostProcess: (params: InspectHostProcessParams) =>
    rpc<AckResult>("ssh.processReload", params),
  stopHostContainer: (params: InspectHostContainerParams) =>
    rpc<AckResult>("ssh.containerStop", params),
  tailHostLog: (params: TailHostLogParams) => rpc<TailHostLogResult>("ssh.tailLog", params),
  listHostPaths: (params: ListHostPathsParams) => rpc<ListHostPathsResult>("ssh.listPaths", params),
  listTerminalHistory: (params: ListTerminalHistoryParams) =>
    rpc<ListTerminalHistoryResult>("ssh.historyList", params),
  recordTerminalHistory: (params: RecordTerminalHistoryParams) =>
    rpc<TerminalHistoryResult>("ssh.historyRecord", params),
  clearTerminalHistory: (params: ClearTerminalHistoryParams) =>
    rpc<AckResult>("ssh.historyClear", params),
  watchHostProcess: (params: WatchHostProcessParams) =>
    rpc<ProcessWatchResult>("ssh.watchProcess", params),
  unwatchHostProcess: (params: UnwatchHostProcessParams) =>
    rpc<AckResult>("ssh.unwatchProcess", params),
  listProcessWatches: (params: ListProcessWatchesParams) =>
    rpc<ListProcessWatchesResult>("ssh.listProcessWatches", params),

  listNotifyChannels: () => rpc<ListNotifyChannelsResult>("notify.listChannels"),
  createNotifyChannel: (params: CreateNotifyChannelParams) =>
    rpc<NotifyChannelResult>("notify.createChannel", params),
  updateNotifyChannel: (params: UpdateNotifyChannelParams) =>
    rpc<NotifyChannelResult>("notify.updateChannel", params),
  deleteNotifyChannel: (params: DeleteNotifyChannelParams) =>
    rpc<DeleteResult>("notify.deleteChannel", params),

  openShellSession: (params: OpenShellSessionParams) =>
    rpc<ShellSessionResult>("shell.open", params),
  writeShellSession: (params: WriteShellSessionParams) => rpc<AckResult>("shell.write", params),
  resizeShellSession: (params: ResizeShellSessionParams) => rpc<AckResult>("shell.resize", params),
  closeShellSession: (params: CloseShellSessionParams) => rpc<AckResult>("shell.close", params),
  listShellSessions: () => rpc<ListShellSessionsResult>("shell.list"),
  attachShellSession: (params: AttachShellSessionParams) =>
    rpc<AttachShellSessionResult>("shell.attach", params),
  renameShellSession: (params: RenameShellSessionParams) =>
    rpc<ShellSessionResult>("shell.rename", params),

  openSftpSession: (params: OpenSftpSessionParams) => rpc<SftpSessionResult>("sftp.open", params),
  listSftpSessions: () => rpc<ListSftpSessionsResult>("sftp.sessions"),
  listSftpDirectory: (params: ListSftpDirectoryParams) =>
    rpc<ListSftpDirectoryResult>("sftp.list", params),
  realpathSftp: (params: RealpathSftpParams) => rpc<RealpathSftpResult>("sftp.realpath", params),
  readSftpFile: (params: ReadSftpFileParams) => rpc<ReadSftpFileResult>("sftp.read", params),
  writeSftpFile: (params: WriteSftpFileParams) => rpc<WriteSftpFileResult>("sftp.write", params),
  uploadSftpFile: (params: UploadSftpFileParams) => rpc<SftpTransferResult>("sftp.upload", params),
  downloadSftpFile: (params: DownloadSftpFileParams) =>
    rpc<SftpTransferResult>("sftp.download", params),
  packUploadSftp: (params: PackUploadSftpParams) =>
    rpc<SftpTransferResult>("sftp.packUpload", params),
  packDownloadSftp: (params: PackDownloadSftpParams) =>
    rpc<SftpTransferResult>("sftp.packDownload", params),
  deleteSftpEntry: (params: DeleteSftpEntryParams) => rpc<AckResult>("sftp.delete", params),
  createSftpEntry: (params: CreateSftpEntryParams) => rpc<AckResult>("sftp.create", params),
  renameSftpEntry: (params: RenameSftpParams) => rpc<AckResult>("sftp.rename", params),
  chmodSftpEntry: (params: ChmodSftpParams) => rpc<AckResult>("sftp.chmod", params),
  quickDeleteSftpEntry: (params: DeleteSftpEntryParams) =>
    rpc<AckResult>("sftp.quickDelete", params),
  cancelSftpTransfer: (params: CancelSftpTransferParams) =>
    rpc<SftpTransferResult>("sftp.cancelTransfer", params),
  closeSftpSession: (params: CloseSftpSessionParams) => rpc<AckResult>("sftp.close", params),

  subscribe: (params: SubscribeParams) => rpc<SubscribeResult>("events.subscribe", params),
  unsubscribe: (params: UnsubscribeParams) => rpc<AckResult>("events.unsubscribe", params),

  getSettings: () => rpc<SettingsResult>("settings.get"),
  updateSettings: (params: UpdateSettingsParams) => rpc<SettingsResult>("settings.update", params),
};

/** Reads a local image as a data URL for the terminal backdrop. */
export async function readLocalImage(path: string): Promise<string> {
  if (!isDesktopHost()) {
    hostUnavailable();
  }
  try {
    return await invoke<string>("read_local_image", { path });
  } catch (error) {
    throw toDaemonError(error);
  }
}
