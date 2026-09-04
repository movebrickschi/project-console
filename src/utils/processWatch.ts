import type { HostProcessDetails, ProcessWatch, ProcessWatchKind } from "../api/generated";

const INTERPRETERS = new Set([
  "java",
  "python",
  "python3",
  "node",
  "nodejs",
  "php",
  "ruby",
  "perl",
  "bash",
  "sh",
  "dash",
  "dotnet",
]);

export interface ResolvedWatch {
  kind: ProcessWatchKind;
  target: string;
  label: string;
}

export function resolveWatchTarget(details: HostProcessDetails): ResolvedWatch | null {
  const container = containerTarget(details);
  if (container !== null) {
    const name = details.managed?.kind === "container" ? details.managed.name : "";
    return {
      kind: "container",
      target: container,
      label: name || container,
    };
  }
  const unit = systemdUnit(details);
  if (unit !== null) {
    return {
      kind: "systemd",
      target: unit,
      label: details.process.label || details.process.command || unit,
    };
  }
  return exeTarget(details);
}

export function watchMatchesDetails(
  watch: ProcessWatch,
  details: HostProcessDetails | null,
): boolean {
  if (details === null) {
    return false;
  }
  const resolved = resolveWatchTarget(details);
  return resolved !== null && resolved.kind === watch.kind && resolved.target === watch.target;
}

export function isWindowsHost(os: string | null | undefined): boolean {
  return Boolean(os && /windows/i.test(os));
}

export function watchReason(
  details: HostProcessDetails | null,
  os?: string | null,
): string | null {
  if (isWindowsHost(os)) {
    return "Windows 主机还不支持进程告警";
  }
  if (details === null) {
    return "先打开进程详情再开启告警";
  }
  if (resolveWatchTarget(details) !== null) {
    return null;
  }
  return "没有稳定的 systemd 单元、容器或可区分的程序路径，无法看守";
}

function containerTarget(details: HostProcessDetails): string | null {
  const id = details.process.containerId?.trim() || "";
  if (id === "") {
    return null;
  }
  const name = details.managed?.kind === "container" ? details.managed.name.trim() : "";
  if (name !== "" && name !== id && !isHexId(name)) {
    return name;
  }
  return id;
}

function systemdUnit(details: HostProcessDetails): string | null {
  if ((details.process.containerId ?? "").trim() !== "") {
    return null;
  }
  const names = [
    details.managed?.kind === "systemd" ? details.managed.name : "",
    details.process.unit ?? "",
  ];
  return names.find(isWatchableUnit) ?? null;
}

/** `user@UID.service` is the per-user manager, not the app; it never goes down with it. */
function isWatchableUnit(name: string): boolean {
  return name.endsWith(".service") && name !== ".service" && !name.startsWith("user@");
}

function exeTarget(details: HostProcessDetails): ResolvedWatch | null {
  const exe = details.exe?.trim() ?? "";
  if (!exe.startsWith("/")) {
    return null;
  }
  const cwd = details.cwd?.trim() || "";
  // "/" is where most daemons sit, so it cannot tell two of them apart.
  const strongCwd = cwd === "/" ? "" : cwd;
  const disc = firstDiscriminator(details.fullCommand, exe);
  const interpreter = INTERPRETERS.has(commOf(exe));
  const extra = strongCwd || disc || (interpreter ? "" : cwd);
  if (!extra) {
    return null;
  }
  return {
    kind: "exe",
    target: `${exe}\n${extra}`,
    label: details.process.label || commOf(exe),
  };
}

function firstDiscriminator(fullCommand: string, exe: string): string {
  const parts = fullCommand.split(/\s+/).filter(Boolean).slice(1);
  for (const part of parts) {
    if (part.startsWith("-")) {
      continue;
    }
    const base = commOf(part);
    if (INTERPRETERS.has(base) || part === exe) {
      continue;
    }
    return part;
  }
  return "";
}

function commOf(path: string): string {
  const parts = path.split("/");
  return parts[parts.length - 1] || path;
}

function isHexId(value: string): boolean {
  return (value.length === 12 || value.length >= 64) && /^[0-9a-fA-F]+$/.test(value);
}
