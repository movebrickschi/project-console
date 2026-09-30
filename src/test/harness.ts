import { createPinia, setActivePinia } from "pinia";

import { resetDaemonBridge } from "../api/events";
import type {
  Command,
  ConnectionStatus,
  EventNotification,
  Host,
  NotifyChannel,
  ProcessWatch,
  Project,
  Run,
  RpcMethod,
  Settings,
  SftpEntry,
  SftpSessionInfo,
  SftpTransfer,
  ShellSessionInfo,
  SshSessionInfo,
} from "../api/generated";
import { setClipboardText } from "./tauri-clipboard";
import { setInvokeHandler } from "./tauri-core";
import { emitHostEvent, resetHostEvents } from "./tauri-event";
import { resetNotifications } from "./tauri-notification";
import { resetWindow } from "./tauri-window";

export type RpcHandlers = Partial<Record<RpcMethod, (params: never) => unknown>>;

export interface FakeHost {
  status: ConnectionStatus;
  /** Every `daemon_call` the view performed, in order. */
  calls: { method: RpcMethod; params: unknown }[];
  /** Login entry the host would have written, as the app sees it. */
  launchAtLogin: boolean;
  /** Every `set_launch_at_login` the view performed, in order. */
  launchAtLoginWrites: boolean[];
  /** Set to make the next login-entry write fail. */
  launchAtLoginError: { message: string; unsupported: boolean } | null;
  /** Every `open_project_directory` the view performed, in order. */
  directoryOpens: string[];
  emitEvent: (notification: EventNotification) => void;
  emitStatus: (status: ConnectionStatus) => void;
  setHandlers: (handlers: RpcHandlers) => void;
}

export function connectedStatus(overrides: Partial<ConnectionStatus> = {}): ConnectionStatus {
  return {
    state: "connected",
    attempt: 0,
    protocolVersion: 1,
    daemonVersion: "0.1.0",
    sessionId: "session-1",
    daemonPid: 4242,
    incompatible: false,
    message: null,
    ...overrides,
  };
}

export function sampleProject(overrides: Partial<Project> = {}): Project {
  return {
    id: "project-1",
    name: "示例项目",
    rootPath: "C:/work/demo",
    description: "示例描述",
    tags: ["rust"],
    archived: false,
    pinned: false,
    git: { isRepository: true, branch: "main", remoteUrl: null },
    createdAt: "2026-07-01T00:00:00Z",
    updatedAt: "2026-07-02T00:00:00Z",
    ...overrides,
  };
}

export function sampleCommand(overrides: Partial<Command> = {}): Command {
  return {
    id: "command-1",
    projectId: "project-1",
    name: "开发服务",
    program: "pnpm",
    args: ["dev"],
    cwd: null,
    env: {},
    executionMode: "direct",
    autostart: false,
    restartPolicy: "never",
    stopTimeoutMs: 5_000,
    sortOrder: 0,
    createdAt: "2026-07-01T00:00:00Z",
    updatedAt: "2026-07-01T00:00:00Z",
    ...overrides,
  };
}

export function sampleRun(overrides: Partial<Run> = {}): Run {
  return {
    id: "run-1",
    commandId: "command-1",
    pid: 1234,
    state: "running",
    startedAt: "2026-07-30T10:00:00Z",
    endedAt: null,
    exitCode: null,
    terminationReason: null,
    restartAttempt: 0,
    ...overrides,
  };
}

export function sampleHost(overrides: Partial<Host> = {}): Host {
  return {
    id: "host-1",
    name: "示例服务器",
    address: "192.168.1.10",
    port: 22,
    username: "root",
    authMethod: "password",
    privateKeyPath: null,
    group: "",
    tags: ["centos"],
    hasSecret: true,
    hasSudoSecret: false,
    createdAt: "2026-07-01T00:00:00Z",
    updatedAt: "2026-07-02T00:00:00Z",
    lastConnectedAt: null,
    ...overrides,
  };
}

export function sampleSshSession(overrides: Partial<SshSessionInfo> = {}): SshSessionInfo {
  return {
    id: "ssh-session-1",
    hostId: "host-1",
    hostName: "示例服务器",
    address: "192.168.1.10",
    port: 22,
    username: "root",
    state: "connected",
    startedAt: "2026-08-13T08:00:00Z",
    endedAt: null,
    error: null,
    lastSeq: 0,
    ...overrides,
  };
}

export function sampleShellSession(overrides: Partial<ShellSessionInfo> = {}): ShellSessionInfo {
  return {
    id: "shell-session-1",
    title: "PowerShell",
    shell: "powershell.exe",
    cwd: "C:/Users/Administrator",
    state: "connected",
    startedAt: "2026-08-13T08:00:00Z",
    endedAt: null,
    error: null,
    lastSeq: 0,
    ...overrides,
  };
}

export function sampleSftpSession(overrides: Partial<SftpSessionInfo> = {}): SftpSessionInfo {
  return {
    id: "sftp-session-1",
    hostId: "host-1",
    hostName: "示例服务器",
    address: "192.168.1.10",
    port: 22,
    username: "root",
    state: "connected",
    homeDirectory: "/root",
    startedAt: "2026-08-13T08:00:00Z",
    endedAt: null,
    error: null,
    ...overrides,
  };
}

export function sampleSftpEntry(overrides: Partial<SftpEntry> = {}): SftpEntry {
  return {
    name: "app.log",
    path: "/root/app.log",
    isDir: false,
    isSymlink: false,
    size: 2_048,
    modifiedAt: "2026-08-13T07:00:00Z",
    permissions: "-rw-r--r--",
    owner: "root",
    group: "root",
    ...overrides,
  };
}

export function sampleSftpTransfer(overrides: Partial<SftpTransfer> = {}): SftpTransfer {
  return {
    id: "transfer-1",
    sessionId: "sftp-session-1",
    kind: "upload",
    fileName: "app.log",
    remotePath: "/root/app.log",
    localPath: "C:/downloads/app.log",
    transferredBytes: 0,
    totalBytes: 2_048,
    state: "running",
    error: null,
    startedAt: "2026-08-13T08:00:00Z",
    ...overrides,
  };
}

export function sampleNotifyChannel(overrides: Partial<NotifyChannel> = {}): NotifyChannel {
  return {
    id: "channel-1",
    name: "运维群",
    webhookUrl: "https://oapi.dingtalk.com/robot/send?access_token=abcdef0123456789",
    secret: null,
    createdAt: "2026-07-01T00:00:00Z",
    updatedAt: "2026-07-02T00:00:00Z",
    ...overrides,
  };
}

export function sampleProcessWatch(overrides: Partial<ProcessWatch> = {}): ProcessWatch {
  return {
    id: "watch-1",
    hostId: "host-1",
    channelId: "channel-1",
    kind: "systemd",
    target: "nginx.service",
    label: "Nginx",
    scope: "system",
    createdAt: "2026-07-01T00:00:00Z",
    updatedAt: "2026-07-02T00:00:00Z",
    lastError: null,
    ...overrides,
  };
}

export function sampleSettings(overrides: Partial<Settings> = {}): Settings {
  return {
    theme: "system",
    logRetention: {
      maxFileBytes: 8 * 1024 * 1024,
      maxTotalBytes: 512 * 1024 * 1024,
      maxFilesPerCommand: 64,
    },
    maxRunsPerCommand: 200,
    defaultStopTimeoutMs: 10_000,
    launchDaemonAtLogin: false,
    terminalBackgroundPath: null,
    terminalBackgroundOpacity: 14,
    ...overrides,
  };
}

/**
 * Installs a fake desktop host plus a fresh Pinia instance.
 *
 * Unhandled methods reject with a daemon-shaped error so views must handle them.
 */
export function installFakeHost(handlers: RpcHandlers = {}): FakeHost {
  resetHostEvents();
  resetDaemonBridge();
  resetNotifications();
  resetWindow();
  setClipboardText(null);
  setActivePinia(createPinia());
  Object.defineProperty(window, "__TAURI_INTERNALS__", {
    configurable: true,
    writable: true,
    value: {},
  });

  const host: FakeHost = {
    status: connectedStatus(),
    calls: [],
    launchAtLogin: false,
    launchAtLoginWrites: [],
    launchAtLoginError: null,
    directoryOpens: [],
    emitEvent: (notification) => emitHostEvent("daemon-event", notification),
    emitStatus: (status) => {
      host.status = status;
      emitHostEvent("daemon-status", status);
    },
    setHandlers: (next) => {
      current = { ...current, ...next };
    },
  };

  let current: RpcHandlers = handlers;

  setInvokeHandler((command, args) => {
    if (command === "daemon_status") {
      return host.status;
    }
    if (command === "daemon_reconnect") {
      return null;
    }
    if (command === "launch_at_login_enabled") {
      return host.launchAtLogin;
    }
    if (command === "set_launch_at_login") {
      const enabled = args["enabled"] === true;
      if (host.launchAtLoginError !== null) {
        throw host.launchAtLoginError;
      }
      host.launchAtLoginWrites.push(enabled);
      host.launchAtLogin = enabled;
      return null;
    }
    if (command === "open_project_directory") {
      host.directoryOpens.push(args["projectId"] as string);
      return null;
    }
    if (command === "read_local_image") {
      return "data:image/png;base64,AAAA";
    }
    if (command !== "daemon_call") {
      throw { code: -32601, message: `unexpected host command ${command}` };
    }
    const method = args["method"] as RpcMethod;
    const params = args["params"];
    host.calls.push({ method, params });
    const handler = current[method];
    if (handler === undefined) {
      throw { code: -32601, message: `unhandled method ${method}` };
    }
    return handler(params as never);
  });

  return host;
}
