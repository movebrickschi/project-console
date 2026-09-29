import { flushPromises, mount } from "@vue/test-utils";
import { beforeEach, describe, expect, it } from "vitest";
import { createMemoryHistory, createRouter, type Router } from "vue-router";

import type { OpenShellSessionParams, ShellSessionInfo } from "../api/generated";
import { installFakeHost, sampleShellSession } from "../test/harness";
import LocalConsoleView from "./LocalConsoleView.vue";

function setup(items: ShellSessionInfo[]): OpenShellSessionParams[] {
  const opened: OpenShellSessionParams[] = [];
  installFakeHost({
    "events.subscribe": () => ({ subscriptionId: "sub-1" }),
    "shell.list": () => ({ items }),
    "shell.open": (params: OpenShellSessionParams) => {
      opened.push(params);
      return { session: sampleShellSession({ state: "connecting" }) };
    },
  });
  return opened;
}

function testRouter(): Router {
  return createRouter({
    history: createMemoryHistory(),
    routes: [{ path: "/console", name: "console", component: { template: "<div />" } }],
  });
}

async function mountView() {
  const router = testRouter();
  await router.push({ name: "console" });
  await router.isReady();
  const wrapper = mount(LocalConsoleView, {
    global: { plugins: [router], stubs: { ShellTerminal: true } },
  });
  await flushPromises();
  return wrapper;
}

describe("LocalConsoleView", () => {
  beforeEach(() => {
    window.localStorage.clear();
  });

  it("shows an empty state when no console is open", async () => {
    setup([]);
    const wrapper = await mountView();

    expect(wrapper.text()).toContain("还没有本地控制台");
    expect(wrapper.findAll(".terminal-pane")).toHaveLength(0);
  });

  it("opens a console from the empty state", async () => {
    const opened = setup([]);
    const wrapper = await mountView();

    await wrapper.get(".button--primary").trigger("click");
    await flushPromises();

    expect(opened).toEqual([{ cols: 120, rows: 30, cwd: null }]);
  });

  it("keeps a pane for each local session without mixing SSH", async () => {
    setup([
      sampleShellSession({ id: "shell-session-1", title: "PowerShell" }),
      sampleShellSession({ id: "shell-session-2", title: "PowerShell 2" }),
    ]);
    const wrapper = await mountView();

    expect(wrapper.findAll(".terminal-pane")).toHaveLength(2);
    expect(wrapper.findAll("shell-terminal-stub")).toHaveLength(2);
    expect(wrapper.text()).not.toContain("打开终端");
  });

  it("surfaces a failed launch on the pane", async () => {
    setup([sampleShellSession({ state: "failed", error: "找不到 shell" })]);
    const wrapper = await mountView();

    expect(wrapper.text()).toContain("启动失败：找不到 shell");
    const reconnect = wrapper.findAll("button").find((button) => button.text() === "连接");
    expect(reconnect).toBeDefined();
  });
});
