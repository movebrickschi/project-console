import { flushPromises, mount } from "@vue/test-utils";
import { beforeEach, describe, expect, it } from "vitest";
import { createMemoryHistory, createRouter, type Router } from "vue-router";

import type { Host, OpenSftpSessionParams, OpenSshSessionParams } from "../api/generated";
import { installFakeHost, sampleHost, sampleSftpSession, sampleSshSession } from "../test/harness";
import SessionLauncher from "./SessionLauncher.vue";

interface Fixtures {
  openedSsh: OpenSshSessionParams[];
  openedSftp: OpenSftpSessionParams[];
}

function setup(hosts: Host[] = []): Fixtures {
  const openedSsh: OpenSshSessionParams[] = [];
  const openedSftp: OpenSftpSessionParams[] = [];

  installFakeHost({
    "events.subscribe": () => ({ subscriptionId: "sub-1" }),
    "hosts.list": () => ({ items: hosts }),
    "ssh.open": (params: OpenSshSessionParams) => {
      openedSsh.push(params);
      return { session: sampleSshSession({ hostId: params.hostId, state: "connecting" }) };
    },
    "sftp.open": (params: OpenSftpSessionParams) => {
      openedSftp.push(params);
      return {
        session: sampleSftpSession({
          hostId: params.hostId,
          state: "connecting",
          homeDirectory: null,
        }),
      };
    },
    "ssh.list": () => ({ items: [] }),
    "shell.list": () => ({ items: [] }),
    "sftp.sessions": () => ({ items: [] }),
  });

  return { openedSsh, openedSftp };
}

function testRouter(): Router {
  return createRouter({
    history: createMemoryHistory(),
    routes: [
      { path: "/hosts", name: "hosts", component: { template: "<div />" } },
      { path: "/ssh", name: "ssh", redirect: { name: "hosts" } },
      { path: "/files", name: "files", redirect: { name: "hosts" } },
    ],
  });
}

async function mountLauncher(mode: "ssh" | "sftp", router?: Router) {
  const resolved = router ?? testRouter();
  await resolved.push({ name: "hosts" });
  await resolved.isReady();
  const wrapper = mount(SessionLauncher, {
    props: { mode },
    global: { plugins: [resolved] },
  });
  await flushPromises();
  return { wrapper, router: resolved };
}

describe("SessionLauncher", () => {
  beforeEach(() => {
    window.localStorage.clear();
  });

  it("does not offer a local console among SSH hosts", async () => {
    setup([]);
    const { wrapper } = await mountLauncher("ssh");

    expect(wrapper.text()).toContain("打开终端");
    expect(wrapper.text()).not.toContain("本地控制台");
    expect(wrapper.find(".local-console").exists()).toBe(false);
  });

  it("asks to register a host when the list is empty", async () => {
    setup([]);
    const { wrapper } = await mountLauncher("ssh");

    expect(wrapper.text()).toContain("打开终端");
    expect(wrapper.text()).toContain("还没有登记主机");
    expect(wrapper.findAll(".host-row")).toHaveLength(0);
  });

  it("opens an SSH session from a host row", async () => {
    const fixtures = setup([sampleHost()]);
    const { wrapper, router } = await mountLauncher("ssh");

    expect(wrapper.text()).toContain("示例服务器");
    await wrapper.get(".host-row").trigger("click");
    await flushPromises();

    expect(fixtures.openedSsh).toEqual([{ hostId: "host-1", cols: 120, rows: 30 }]);
    expect(router.currentRoute.value.name).toBe("hosts");
  });

  it("opens an SFTP session from a host row in files mode", async () => {
    const fixtures = setup([sampleHost()]);
    const { wrapper, router } = await mountLauncher("sftp");

    await wrapper.get(".host-row").trigger("click");
    await flushPromises();

    expect(fixtures.openedSftp).toEqual([{ hostId: "host-1" }]);
    expect(router.currentRoute.value.name).toBe("hosts");
  });

  it("opens the other session kind from the secondary control", async () => {
    const fixtures = setup([sampleHost()]);
    const { wrapper, router } = await mountLauncher("ssh");

    const secondary = wrapper.get(".host-secondary");
    // A real sibling button, so keyboard users can reach it.
    expect(secondary.element.tagName).toBe("BUTTON");
    expect(secondary.element.closest(".host-row")).toBeNull();
    await secondary.trigger("click");
    await flushPromises();

    expect(fixtures.openedSftp).toEqual([{ hostId: "host-1" }]);
    expect(router.currentRoute.value.name).toBe("hosts");
  });
});
