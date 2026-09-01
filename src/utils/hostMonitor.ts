import { formatBytes, formatDuration } from "./format";

const HISTORY_LIMIT = 60;

/** Fit the sparkline to the sample range so small occupancy swings stay visible. */
export const SPREAD_DOMAIN = "spread" as const;

export type SparklineDomain = { min: number; max: number } | typeof SPREAD_DOMAIN;

/** Rolling series kept in the GUI for sparkline charts. */
export interface MonitorSeries {
  /** Overall CPU occupancy, 0–100. */
  cpu: number[];
  /** Memory occupancy as a percent of total, 0–100. */
  mem: number[];
  nics: Record<string, { rx: number[]; tx: number[] }>;
  /** Per-core occupancy histories, 0–100, indexed by core number. */
  cores: number[][];
}

export function emptySeries(): MonitorSeries {
  return { cpu: [], mem: [], nics: {}, cores: [] };
}

export function pushSample(
  series: MonitorSeries,
  cpuPercentMilli: number | null,
  memUsedBytes: number | null,
  nics: Array<{ name: string; rxBps: number; txBps: number }>,
  memTotalBytes: number | null = null,
  corePercents: number[] = [],
): MonitorSeries {
  const cpu = pushPoint(series.cpu, cpuPercentMilli === null ? 0 : cpuPercentMilli / 1_000);
  const mem = pushPoint(series.mem, usageRatio(memUsedBytes, memTotalBytes) * 100);
  const nextNics = { ...series.nics };
  for (const nic of nics) {
    const previous = nextNics[nic.name] ?? { rx: [], tx: [] };
    nextNics[nic.name] = {
      rx: pushPoint(previous.rx, nic.rxBps),
      tx: pushPoint(previous.tx, nic.txBps),
    };
  }
  const cores = corePercents.map((percent, index) =>
    pushPoint(series.cores[index] ?? [], percent),
  );
  return { cpu, mem, nics: nextNics, cores };
}

function pushPoint(values: number[], next: number): number[] {
  const copy = values.length >= HISTORY_LIMIT ? values.slice(1) : values.slice();
  copy.push(next);
  return copy;
}

export function formatMilli(value: number | null, digits = 2): string {
  if (value === null) {
    return "-";
  }
  return (value / 1_000).toFixed(digits);
}

export function formatPercentMilli(value: number | null): string {
  if (value === null) {
    return "-";
  }
  return `${formatMilli(value, 1)}%`;
}

export function formatUptimeSecs(value: number | null): string {
  if (value === null) {
    return "-";
  }
  const days = Math.floor(value / 86_400);
  if (days > 0) {
    return `${days} 天`;
  }
  return formatDuration(value * 1_000);
}

export function formatRate(bytesPerSecond: number): string {
  return `${formatBytes(bytesPerSecond)}/s`;
}

/** Dense SI sizes matching the host monitor density (`18.0G`, `31.8KB`). */
export function formatCompactBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes < 0) {
    return "-";
  }
  const units = ["B", "KB", "MB", "G", "T"] as const;
  const steps = [1, 1_000, 1_000_000, 1_000_000_000, 1_000_000_000_000];
  let unit = 0;
  while (unit < units.length - 1 && bytes >= (steps[unit + 1] ?? Number.POSITIVE_INFINITY)) {
    unit += 1;
  }
  const value = bytes / (steps[unit] ?? 1);
  if (unit === 0) {
    return `${Math.round(value)} B`;
  }
  const digits = value >= 100 ? 0 : 1;
  return `${value.toFixed(digits)}${units[unit] ?? "B"}`;
}

export function formatCompactRate(bytesPerSecond: number): string {
  return `${formatCompactBytes(bytesPerSecond)}/s`;
}

/** RSS as in process managers: `47.5 M`, `4.8 M`. */
export function formatProcessMem(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes < 0) {
    return "-";
  }
  if (bytes < 1_000) {
    return `${Math.round(bytes)} B`;
  }
  if (bytes < 1_000_000) {
    return `${(bytes / 1_000).toFixed(1)} K`;
  }
  if (bytes < 1_000_000_000) {
    return `${(bytes / 1_000_000).toFixed(1)} M`;
  }
  return `${(bytes / 1_000_000_000).toFixed(1)} G`;
}

/** `06-12 16:31:10` from elapsed seconds; `-` when the host omitted start. */
export function formatProcessStart(etimeSecs: number | null, now = Date.now()): string {
  if (etimeSecs === null || !Number.isFinite(etimeSecs) || etimeSecs < 0) {
    return "-";
  }
  const started = new Date(now - etimeSecs * 1_000);
  if (Number.isNaN(started.getTime())) {
    return "-";
  }
  const pad = (part: number): string => String(part).padStart(2, "0");
  return (
    `${pad(started.getMonth() + 1)}-${pad(started.getDate())} ` +
    `${pad(started.getHours())}:${pad(started.getMinutes())}:${pad(started.getSeconds())}`
  );
}

/** `as of Mon Aug 31 03:58:38 PM CST 2026` */
export function formatAsOf(value: string | null): string {
  if (value === null || value === "") {
    return "";
  }
  const parsed = new Date(value);
  if (Number.isNaN(parsed.getTime())) {
    return "";
  }
  return `as of ${parsed.toString().replace(/ \([^)]*\)$/, "")}`;
}

export function formatTimezone(value: string | null): string {
  if (value === null || value.trim() === "") {
    return "-";
  }
  const trimmed = value.trim();
  if (trimmed.startsWith("+") || trimmed.startsWith("-")) {
    return `GMT${trimmed}`;
  }
  return trimmed;
}

export type CoreCellTone = "idle" | "mid" | "busy" | "empty";

export function coreCellTone(percent: number | undefined): CoreCellTone {
  if (percent === undefined) {
    return "empty";
  }
  if (percent >= 70) {
    return "busy";
  }
  if (percent >= 25) {
    return "mid";
  }
  return "idle";
}

export function usageRatio(used: number | null, total: number | null): number {
  if (used === null || total === null || total <= 0) {
    return 0;
  }
  return Math.min(1, Math.max(0, used / total));
}

export function sparklinePoints(values: number[], width: number, height: number): string {
  return sparklinePath(values, width, height).line;
}

function resolveDomain(values: number[], domain?: SparklineDomain): { min: number; max: number } {
  if (domain === SPREAD_DOMAIN) {
    const lo = Math.min(...values);
    const hi = Math.max(...values);
    const span = hi - lo;
    if (span < 1e-6) {
      const pad = Math.max(Math.abs(hi) * 0.02, 0.5);
      return { min: hi - pad, max: hi + pad };
    }
    const extra = Math.max(span * 0.2, 0.05);
    return { min: lo - extra, max: hi + extra };
  }
  if (domain !== undefined) {
    return domain;
  }
  return { min: Math.min(...values, 0), max: Math.max(...values, 1) };
}

/** Line plus a closed area path so the chart can be filled, not just stroked. */
export function sparklinePath(
  values: number[],
  width: number,
  height: number,
  pad = 2,
  domain?: SparklineDomain,
): { line: string; area: string } {
  if (values.length === 0) {
    return { line: "", area: "" };
  }
  const innerWidth = Math.max(width - pad * 2, 1);
  const innerHeight = Math.max(height - pad * 2, 1);
  const { min, max } = resolveDomain(values, domain);
  const span = Math.max(max - min, Number.EPSILON);
  const last = values.length - 1;
  const points = values.map((value, index) => {
    const x = pad + (last === 0 ? 0 : (index / last) * innerWidth);
    const ratio = Math.min(1, Math.max(0, (value - min) / span));
    const y = pad + innerHeight - ratio * innerHeight;
    return `${x.toFixed(2)},${y.toFixed(2)}`;
  });
  const line = points.join(" ");
  const floor = (pad + innerHeight).toFixed(2);
  const area = `${pad.toFixed(2)},${floor} ${line} ${(pad + innerWidth).toFixed(2)},${floor}`;
  return { line, area };
}

export function defaultNicNames(names: string[]): string[] {
  const withoutLoopback = names.filter((name) => !/^lo\d*$/i.test(name) && name !== "Loopback");
  return withoutLoopback.length > 0 ? withoutLoopback : names;
}
