import { flushPromises, mount } from "@vue/test-utils";
import { beforeEach, describe, expect, it } from "vitest";
import { createMemoryHistory, createRouter, type Router } from "vue-router";

import type {
  Host,
  OpenSftpSessionParams,
  OpenSshSessionParams,
  SftpSessionInfo,
  SshSessionInfo,
} from "../api/generated";
import { installFakeHost, sampleHost, sampleSftpSession, sampleSshSession } from "../test/harness";
import SshTerminalView from "./SshTerminalView.vue";

interface ViewFixtures {
  openedSsh: OpenSshSessionParams[];
  openedSftp: OpenSftpSessionParams[];
}

function setup(
  items: SshSessionInfo[],
  hosts: Host[] = [],
  sftpItems: SftpSessionInfo[] = [],
): ViewFixtures {
  const openedSsh: OpenSshSessionParams[] = [];
  const openedSftp: OpenSftpSessionParams[] = [];
  installFakeHost({
    "events.subscribe": () => ({ subscriptionId: "sub-1" }),
    "ssh.list": () => ({ items }),
    "shell.list": () => ({ items: [] }),
    "hosts.list": () => ({ items: hosts }),
    "ssh.open": (params: OpenSshSessionParams) => {
      openedSsh.push(params);
      return { session: sampleSshSession({ hostId: params.hostId, state: "connecting" }) };
    },
    "sftp.sessions": () => ({ items: sftpItems }),
    "sftp.open": (params: OpenSftpSessionParams) => {
      openedSftp.push(params);
      return { session: sampleSftpSession({ hostId: params.hostId, state: "connecting" }) };
    },
    "sftp.list": () => ({ path: "/", entries: [] }),
    "ssh.monitor": () => ({ snapshot: null }),
    "ssh.historyList": () => ({ items: [] }),
  });
  return { openedSsh, openedSftp };
}

function testRouter(): Router {
  return createRouter({
    history: createMemoryHistory(),
    routes: [
      { path: "/ssh", name: "ssh", component: { template: "<div />" } },
      { path: "/hosts", name: "hosts", component: { template: "<div />" } },
    ],
  });
}

async function mountView() {
  const router = testRouter();
  await router.push({ name: "ssh" });
  await router.isReady();
  const wrapper = mount(SshTerminalView, {
    global: { plugins: [router], stubs: { SshTerminal: true } },
  });
  await flushPromises();
  return wrapper;
}

describe("SshTerminalView", () => {
  beforeEach(() => {
    window.localStorage.clear();
  });

  it("shows a host launcher when no session is open", async () => {
    setup([], [sampleHost()]);
    const wrapper = await mountView();

    expect(wrapper.text()).toContain("打开终端");
    expect(wrapper.text()).toContain("示例服务器");
    expect(wrapper.text()).not.toContain("本地控制台");
    expect(wrapper.findAll(".session-tab")).toHaveLength(0);
  });

  it("opens a session from the launcher", async () => {
    const fixtures = setup([], [sampleHost()]);
    const wrapper = await mountView();

    await wrapper.get(".host-row").trigger("click");
    await flushPromises();

    expect(fixtures.openedSsh).toEqual([{ hostId: "host-1", cols: 120, rows: 30 }]);
    expect(fixtures.openedSftp).toEqual([]);
  });

  it("keeps a pane for each session without a local tab strip", async () => {
    setup([
      sampleSshSession({ id: "ssh-session-1", hostName: "web-1" }),
      sampleSshSession({ id: "ssh-session-2", hostName: "web-2" }),
    ]);
    const wrapper = await mountView();

    expect(wrapper.findAll(".session-tab")).toHaveLength(0);
    expect(wrapper.findAll(".terminal-pane")).toHaveLength(2);
    expect(wrapper.findAll("ssh-terminal-stub")).toHaveLength(2);
    expect(wrapper.findAll(".workspace-cmd")).toHaveLength(2);
    expect(wrapper.findAll(".files")).toHaveLength(2);
    expect(wrapper.findAll(".monitor")).toHaveLength(2);
  });

  it("surfaces a failed connection on the pane", async () => {
    setup([sampleSshSession({ state: "failed", error: "认证失败" })]);
    const wrapper = await mountView();

    expect(wrapper.text()).toContain("连接失败：认证失败");
  });

  it("shows a file manager when only an SFTP session is open", async () => {
    setup([], [], [sampleSftpSession({ state: "failed", error: "handshake failed" })]);
    const wrapper = await mountView();

    expect(wrapper.text()).not.toContain("打开终端");
    expect(wrapper.find(".manager-pane").exists()).toBe(true);
    expect(wrapper.find(".terminal-pane").exists()).toBe(false);
    expect(wrapper.text()).toContain("handshake failed");
  });
});
