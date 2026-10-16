import type {
  HostContainerDetails,
  HostLogSource,
  HostProcess,
  HostProcessDetails,
  ProcessFamily,
} from "../api/generated";

export type LogSourceRef = {
  source: HostLogSource;
  target: string;
  label: string;
};

export type DetailSection =
  | "summary"
  | "managed"
  | "ports"
  | "config"
  | "command"
  | "cwd"
  | "exe"
  | "unit"
  | "container"
  | "image"
  | "logs"
  | "mounts"
  | "env";

export type ProcessCapabilities = {
  family: ProcessFamily;
  kind: string;
  label: string;
  canRestart: boolean;
  canStop: boolean;
  canReload: boolean;
  canKill: boolean;
  isDangerous: boolean;
  familyHint: string;
  restartHint: string;
  stopHint: string;
  reloadHint: string | null;
  logs: LogSourceRef[];
  sections: DetailSection[];
};

const RELOADABLE = new Set(["nginx", "httpd", "caddy", "haproxy", "lighttpd"]);

export function logSourcesForProcess(process: HostProcess, logPaths: string[]): LogSourceRef[] {
  const items: LogSourceRef[] = [];
  const seen = new Set<string>();
  function push(source: HostLogSource, target: string, label: string): void {
    const key = `${source}:${target}`;
    if (seen.has(key) || target.trim() === "") {
      return;
    }
    seen.add(key);
    items.push({ source, target, label });
  }
  for (const path of logPaths) {
    push("file", path, path);
  }
  if (process.unit) {
    push("journal", process.unit, `journal · ${process.unit}`);
  }
  if (process.containerId) {
    push("container", process.containerId, "容器日志");
  }
  return items;
}

export function logSourcesForContainer(details: HostContainerDetails): LogSourceRef[] {
  const items: LogSourceRef[] = [];
  if (details.logPath) {
    items.push({ source: "file", target: details.logPath, label: details.logPath });
  }
  items.push({ source: "container", target: details.id, label: "容器日志" });
  return items;
}

export function detailSections(family: ProcessFamily): DetailSection[] {
  const rest: DetailSection[] = (() => {
    switch (family) {
      case "web":
      case "data":
      case "queue":
        return ["ports", "config", "logs", "command", "cwd", "exe", "unit", "container", "image", "mounts", "env"];
      case "runtime":
      case "app":
        return ["command", "cwd", "exe", "config", "logs", "ports", "unit", "container", "image", "mounts", "env"];
      case "container":
      case "engine":
        return ["container", "image", "config", "logs", "ports", "command", "cwd", "exe", "unit", "mounts", "env"];
      case "os":
        return ["unit", "config", "logs", "command", "cwd", "exe", "ports", "mounts", "env"];
      default:
        return ["command", "cwd", "exe", "unit", "container", "image", "config", "ports", "logs", "mounts", "env"];
    }
  })();
  return ["summary", "managed", ...rest];
}

export function parentDir(path: string): string {
  const trimmed = path.replace(/\/+$/, "");
  const index = trimmed.lastIndexOf("/");
  if (index <= 0) {
    return "/";
  }
  return trimmed.slice(0, index);
}

export function mountSource(mount: string): string | null {
  const source = mount.split("->")[0]?.trim() ?? "";
  return source.startsWith("/") ? source : null;
}

export function processCapabilities(
  process: HostProcess,
  logPaths: string[] = [],
): ProcessCapabilities {
  const managed = Boolean(process.unit || process.containerId);
  const canReload = process.family === "web" && (Boolean(process.unit) || RELOADABLE.has(process.kind));
  const isDangerous =
    process.family === "os" || process.family === "engine" || process.kind === "sshd";
  return {
    family: process.family,
    kind: process.kind,
    label: process.label,
    canRestart: managed,
    canStop: managed,
    canReload,
    // PID 1 is init whatever it is called; signalling it is never a process-level fix.
    canKill: process.pid !== 1,
    isDangerous,
    familyHint: familyHint(process),
    restartHint: restartHint(process),
    stopHint: stopHint(process),
    reloadHint: canReload
      ? process.unit
        ? `将执行 systemctl reload ${process.unit}。`
        : "将向进程发送重载信号（通常是 HUP）。"
      : null,
    logs: logSourcesForProcess(process, logPaths),
    sections: detailSections(process.family),
  };
}

export function capabilitiesFromDetails(details: HostProcessDetails): ProcessCapabilities {
  return processCapabilities(details.process, details.logPaths);
}

function familyHint(process: HostProcess): string {
  if (process.kind === "sshd") {
    return "系统服务：停止 SSH 会断开当前会话。";
  }
  switch (process.family) {
    case "web":
      return "Web 服务：可重载配置，优先看监听端口和访问 / 错误日志。";
    case "data":
      return "数据服务：重启或停止会中断已有连接。";
    case "queue":
      return "消息队列：重启会中断生产者和消费者。";
    case "runtime":
      return "应用运行时：由 systemd 或容器托管时可重启 / 停止。";
    case "app":
      return "应用服务：由 systemd 或容器托管时可重启 / 停止。";
    case "os":
      return "系统服务：停止可能影响本机访问。";
    case "engine":
      return "容器引擎：停止会影响本机全部容器。";
    case "container":
      return "容器进程：重启 / 停止作用于整个容器。";
    default:
      return managedHint(process);
  }
}

function managedHint(process: HostProcess): string {
  if (process.unit || process.containerId) {
    return "可由 systemd 或容器托管启停。";
  }
  return "普通进程：没有单元或容器时只能结束。";
}

function restartHint(process: HostProcess): string {
  if (process.containerId) {
    return `将执行 docker/podman restart ${process.containerId}，容器内其他进程也会一起重启。`;
  }
  if (process.unit) {
    return `将执行 systemctl restart ${process.unit}。`;
  }
  return "没有容器或 systemd 单元时无法重启。";
}

function stopHint(process: HostProcess): string {
  if (process.kind === "sshd") {
    return "停止 sshd 会断开当前 SSH 会话。";
  }
  if (process.containerId) {
    return `将执行 docker/podman stop ${process.containerId}。`;
  }
  if (process.unit) {
    return `将执行 systemctl stop ${process.unit}。`;
  }
  return "没有容器或 systemd 单元时无法做服务级停止，请用结束发送 TERM。";
}
