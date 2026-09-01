import { flushPromises, mount } from "@vue/test-utils";
import { beforeEach, describe, expect, it } from "vitest";

import type { HostProcess } from "../api/generated";
import { installFakeHost, sampleSshSession } from "../test/harness";
import HostInspectDialog from "./HostInspectDialog.vue";

function sampleProcess(overrides: Partial<HostProcess> = {}): HostProcess {
  return {
    pid: 1109,
    ppid: 1,
    user: "root",
    cpuPercentMilli: 400,
    memPercentMilli: 200,
    rssBytes: 10_600_000,
    state: "S",
    etimeSecs: 86_400,
    command: "argusagent",
    ...overrides,
  };
}

function setup(items: HostProcess[] = [sampleProcess()]) {
  const killed: Array<{ pid: number; signal: string | null }> = [];
  installFakeHost({
    "ssh.processes": () => ({ items }),
    "ssh.connections": () => ({ items: [] }),
    "ssh.killProcess": (params: { pid: number; signal: string | null }) => {
      killed.push({ pid: params.pid, signal: params.signal });
      return { accepted: true };
    },
  });
  return { killed };
}

async function mountDialog(tab: "processes" | "connections" = "processes") {
  const wrapper = mount(HostInspectDialog, {
    props: { open: true, session: sampleSshSession(), tab },
    attachTo: document.body,
  });
  await flushPromises();
  return wrapper;
}

function dialogText(): string {
  return document.body.textContent ?? "";
}

function queryDialog<T extends Element>(selector: string): T {
  const node = document.body.querySelector(selector);
  if (!(node instanceof Element)) {
    throw new Error(`missing ${selector}`);
  }
  return node as T;
}

describe("HostInspectDialog processes", () => {
  beforeEach(() => {
    window.localStorage.clear();
    document.body.innerHTML = "";
  });

  it("lists pid, user, state, cpu, rss memory, start and command", async () => {
    setup();
    await mountDialog();
    const text = dialogText();

    expect(queryDialog<HTMLInputElement>(".search").placeholder).toBe("搜索 PID / 用户 / 命令");
    expect(text).toContain("PID");
    expect(text).toContain("USER");
    expect(text).toContain("STAT");
    expect(text).toContain("CPU");
    expect(text).toContain("MEM");
    expect(text).toContain("START");
    expect(text).toContain("CMD");
    expect(text).toContain("1109");
    expect(text).toContain("root");
    expect(text).toContain("argusagent");
    expect(text).toContain("10.6 M");
    expect(text).toContain("0.4%");
    expect(text).toContain("结束");
    expect(text).toContain("强制结束");
    expect(text).toContain("as of");
  });

  it("filters by pid user and command", async () => {
    setup([
      sampleProcess(),
      sampleProcess({ pid: 42, user: "lxd", command: "mysqld", rssBytes: 375_000_000 }),
    ]);
    await mountDialog();

    const search = queryDialog<HTMLInputElement>(".search");
    search.value = "mysql";
    search.dispatchEvent(new Event("input", { bubbles: true }));
    await flushPromises();
    expect(dialogText()).toContain("mysqld");
    expect(dialogText()).not.toContain("argusagent");
  });

  it("sends TERM from 结束", async () => {
    const fixtures = setup();
    await mountDialog();

    const end = [...document.body.querySelectorAll("button")].find((button) => button.textContent === "结束");
    end?.click();
    await flushPromises();
    const term = [...document.body.querySelectorAll("button")].find((button) => button.textContent === "发送 TERM");
    term?.click();
    await flushPromises();
    expect(fixtures.killed).toEqual([{ pid: 1109, signal: "TERM" }]);
  });

  it("sends KILL from 强制结束", async () => {
    const fixtures = setup();
    await mountDialog();

    const force = [...document.body.querySelectorAll("button")].find(
      (button) => button.textContent?.trim() === "强制结束",
    );
    force?.click();
    await flushPromises();
    const kill = [...document.body.querySelectorAll("button")].find(
      (button) => button.textContent?.trim() === "发送 KILL",
    );
    kill?.click();
    await flushPromises();
    expect(fixtures.killed).toEqual([{ pid: 1109, signal: "KILL" }]);
  });
});
