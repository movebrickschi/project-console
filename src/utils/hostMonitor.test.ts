import { describe, expect, it } from "vitest";

import {
  coreCellTone,
  defaultNicNames,
  emptySeries,
  formatAsOf,
  formatCompactBytes,
  formatMilli,
  formatPercentMilli,
  formatProcessMem,
  formatProcessStart,
  formatTimezone,
  SPREAD_DOMAIN,
  pushSample,
  sparklinePath,
  sparklinePoints,
  usageRatio,
} from "./hostMonitor";

describe("hostMonitor helpers", () => {
  it("formats milli-units as decimals", () => {
    expect(formatMilli(150)).toBe("0.15");
    expect(formatPercentMilli(12_500)).toBe("12.5%");
    expect(formatMilli(null)).toBe("-");
  });

  it("formats process RSS and start time like a process manager", () => {
    expect(formatProcessMem(47_500_000)).toBe("47.5 M");
    expect(formatProcessMem(4_800_000)).toBe("4.8 M");
    expect(formatProcessStart(null)).toBe("-");
    expect(formatProcessStart(0, new Date(2026, 5, 12, 16, 31, 10).getTime())).toBe("06-12 16:31:10");
    expect(formatAsOf("2026-08-31T07:58:38.000Z")).toContain("as of");
  });

  it("caps usage between 0 and 1", () => {
    expect(usageRatio(50, 100)).toBe(0.5);
    expect(usageRatio(200, 100)).toBe(1);
    expect(usageRatio(null, 100)).toBe(0);
  });

  it("prefers non-loopback nics", () => {
    expect(defaultNicNames(["lo", "eth0", "eth1"])).toEqual(["eth0", "eth1"]);
    expect(defaultNicNames(["lo"])).toEqual(["lo"]);
  });

  it("builds sparkline points and keeps a rolling window", () => {
    let series = emptySeries();
    for (let index = 0; index < 65; index += 1) {
      series = pushSample(series, index * 1_000, index, [], 200);
    }
    expect(series.cpu).toHaveLength(60);
    expect(series.mem.at(-1)).toBe(32);
    expect(sparklinePoints([0, 50, 100], 100, 10)).toContain(",");
    const path = sparklinePath([0, 50, 100], 100, 10);
    expect(path.area.startsWith("2.00,")).toBe(true);
    expect(path.line.split(" ")).toHaveLength(3);
  });

  it("stores memory as a percent of total instead of raw bytes", () => {
    const series = pushSample(emptySeries(), 4_000, 512, [], 2_048);
    expect(series.cpu).toEqual([4]);
    expect(series.mem[0]).toBeCloseTo(25);
  });

  it("spreads a stable occupancy series through the middle of the chart", () => {
    const yOf = (line: string): number => Number(line.split(" ")[0]?.split(",")[1]);
    const auto = sparklinePath([25.9, 25.9], 240, 64);
    const spread = sparklinePath([25.9, 25.9], 240, 64, 2, SPREAD_DOMAIN);
    expect(yOf(auto.line)).toBeCloseTo(2, 0);
    expect(yOf(spread.line)).toBeGreaterThan(20);
    expect(yOf(spread.line)).toBeLessThan(44);
  });

  it("amplifies small occupancy swings instead of flattening them", () => {
    const path = sparklinePath([23.0, 23.5, 23.1], 240, 64, 2, SPREAD_DOMAIN);
    const ys = path.line.split(" ").map((point) => Number(point.split(",")[1]));
    expect(Math.max(...ys) - Math.min(...ys)).toBeGreaterThan(20);
  });

  it("keeps a rolling history per CPU core", () => {
    const series = pushSample(emptySeries(), 4_000, 512, [], 2_048, [1.5, 8]);
    expect(series.cores).toEqual([[1.5], [8]]);
  });

  it("formats compact sizes, timezones, and cell tones", () => {
    expect(formatCompactBytes(18_000_000_000)).toBe("18.0G");
    expect(formatCompactBytes(31_800)).toBe("31.8KB");
    expect(formatTimezone("+0800 CST")).toBe("GMT+0800 CST");
    expect(coreCellTone(undefined)).toBe("empty");
    expect(coreCellTone(4)).toBe("idle");
    expect(coreCellTone(40)).toBe("mid");
    expect(coreCellTone(90)).toBe("busy");
  });
});
