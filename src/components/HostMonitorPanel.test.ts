import { flushPromises, mount } from "@vue/test-utils";
import { beforeEach, describe, expect, it } from "vitest";

import type { HostMonitorSnapshot } from "../api/generated";
import { useHostMonitorStore } from "../stores/hostMonitor";
import { installFakeHost, sampleSshSession } from "../test/harness";
import HostMonitorPanel from "./HostMonitorPanel.vue";

function sampleSnapshot(overrides: Partial<HostMonitorSnapshot> = {}): HostMonitorSnapshot {
  return {
    sessionId: "ssh-session-1",
    hostId: "host-1",
    collectedAt: "2026-08-26T00:00:00Z",
    sampleMs: 12,
    hostname: "web-1",
    os: "CentOS Linux",
    kernel: "5.15.0",
    timezone: "+0800 CST",
    ips: ["10.0.0.8"],
    uptimeSecs: 21_000_000,
    load1Milli: 150,
    load5Milli: 100,
    load15Milli: 50,
    cpuPercentMilli: 42_000,
    cpuCores: 4,
    cpuCoreUsage: [
      { index: 0, percentMilli: 4_300 },
      { index: 1, percentMilli: 2_700 },
      { index: 2, percentMilli: 3_700 },
      { index: 3, percentMilli: 4_000 },
    ],
    memUsedBytes: 1_073_741_824,
    memTotalBytes: 31_300_000_000,
    memFreeBytes: 1_300_000_000,
    memCachedBytes: 11_900_000_000,
    swapUsedBytes: 0,
    swapTotalBytes: 1_073_741_824,
    disks: [
      {
        path: "/",
        usedBytes: 290_900_000_000,
        totalBytes: 492_000_000_000,
        availableBytes: 201_100_000_000,
        fstype: "ext4",
        readBytes: 0,
        writeBytes: 0,
        readBps: 0,
        writeBps: 0,
      },
    ],
    nics: [{ name: "eth0", rxBytes: 22_700_000_000, txBytes: 23_500_000_000, rxBps: 17_900, txBps: 31_800 }],
    topProcesses: [
      {
        pid: 1,
        ppid: 0,
        user: "root",
        cpuPercentMilli: 1500,
        memPercentMilli: 200,
        rssBytes: 4096,
        state: "Ss",
        etimeSecs: 3_661,
        command: "systemd",
        kind: "systemd",
        family: "os",
        label: "systemd",
        name: null,
        program: null,
        image: null,
        containerId: null,
        unit: null,
      },
    ],
    error: null,
    ...overrides,
  };
}

describe("HostMonitorPanel", () => {
  beforeEach(() => {
    window.localStorage.clear();
  });

  it("renders snapshot fields from ssh.monitor", async () => {
    installFakeHost({
      "ssh.monitor": () => ({ snapshot: sampleSnapshot() }),
    });
    const wrapper = mount(HostMonitorPanel, {
      props: { session: sampleSshSession(), active: true },
    });
    await flushPromises();

    expect(wrapper.text()).toContain("CentOS Linux");
    expect(wrapper.text()).toContain("4 (Core)");
    expect(wrapper.text()).toContain("GMT+0800 CST");
    expect(wrapper.text()).toContain("243 天");
    expect(wrapper.text()).toContain("已用");
    expect(wrapper.text()).toContain("缓存");
    expect(wrapper.text()).toContain("空闲");
    expect(wrapper.text()).toContain("上传");
    expect(wrapper.text()).toContain("下载");
    expect(wrapper.text()).toContain("31.8KB/s");
    expect(wrapper.text()).toContain("ext4");
    expect(wrapper.text()).toContain("systemd");
    expect(wrapper.text()).toContain("PID 1");
  });

  it("draws one heatmap row per CPU core", async () => {
    installFakeHost({
      "ssh.monitor": () => ({ snapshot: sampleSnapshot() }),
    });
    await useHostMonitorStore().refresh("ssh-session-1");
    const wrapper = mount(HostMonitorPanel, {
      props: { session: sampleSshSession(), active: true },
    });
    await flushPromises();

    expect(wrapper.findAll(".cores li")).toHaveLength(4);
    expect(wrapper.get(".cores li").text()).toContain("4.3%");
    expect(wrapper.findAll(".cell").length).toBeGreaterThan(40);
  });

  it("switches the network chart to the loopback nic", async () => {
    installFakeHost({
      "ssh.monitor": () => ({
        snapshot: sampleSnapshot({
          nics: [
            { name: "eth0", rxBytes: 100, txBytes: 50, rxBps: 1024, txBps: 512 },
            { name: "lo", rxBytes: 10, txBytes: 10, rxBps: 8, txBps: 8 },
          ],
        }),
      }),
    });
    const wrapper = mount(HostMonitorPanel, {
      props: { session: sampleSshSession(), active: true },
    });
    await flushPromises();

    const chips = wrapper.findAll(".chip");
    expect(chips.map((chip) => chip.text())).toEqual(["eth0", "lo"]);
    expect(chips[0]?.attributes("aria-pressed")).toBe("true");
    expect(chips[1]?.attributes("aria-pressed")).toBe("false");

    await chips[1]?.trigger("click");
    expect(chips[1]?.attributes("aria-pressed")).toBe("true");
    expect(chips[0]?.attributes("aria-pressed")).toBe("false");
    expect(wrapper.text()).toContain("8 B/s");
  });

  it("collapses into a rail", async () => {
    installFakeHost({
      "ssh.monitor": () => ({ snapshot: null }),
    });
    const wrapper = mount(HostMonitorPanel, {
      props: { session: sampleSshSession(), active: true },
    });
    await flushPromises();
    await wrapper.get(".collapse").trigger("click");
    expect(wrapper.find(".monitor--collapsed").exists()).toBe(true);
    expect(wrapper.get(".collapse").attributes("title")).toBe("展开监控");
    expect(window.localStorage.getItem("pc.monitor.collapsed")).toBe("1");
  });
});
