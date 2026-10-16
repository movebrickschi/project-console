import { flushPromises, mount } from "@vue/test-utils";
import { beforeEach, describe, expect, it } from "vitest";
import { createMemoryHistory, createRouter, type Router } from "vue-router";

import type {
  CloseSftpSessionParams,
  CloseSshSessionParams,
  Host,
  OpenSftpSessionParams,
  OpenSshSessionParams,
  RenameShellSessionParams,
  SftpSessionInfo,
  ShellSessionInfo,
  SshSessionInfo,
} from "../api/generated";
import { useHostsDrawerStore } from "../stores/hostsDrawer";
import { useSshSessionsStore } from "../stores/sshSessions";
import {
  installFakeHost,
  sampleHost,
  sampleSftpSession,
  sampleShellSession,
  sampleSshSession,
  type FakeHost,
} from "../test/harness";
import WorkspaceTabBar from "./WorkspaceTabBar.vue";

interface Fixtures {
  host: FakeHost;
  openedSsh: OpenSshSessionParams[];
  closedSsh: string[];
  openedSftp: OpenSftpSessionParams[];
  closedSftp: string[];
  renamedShell: RenameShellSessionParams[];
}

function setup(
  sshItems: SshSessionInfo[] = [],
  sftpItems: SftpSessionInfo[] = [],
  hosts: Host[] = [],
  shellItems: ShellSessionInfo[] = [],
): Fixtures {
  const openedSsh: OpenSshSessionParams[] = [];
  const closedSsh: string[] = [];
  const openedSftp: OpenSftpSessionParams[] = [];
  const closedSftp: string[] = [];
  const renamedShell: RenameShellSessionParams[] = [];
  let sshStore = [...sshItems];
  let sftpStore = [...sftpItems];
  let shellStore = [...shellItems];

  const host = installFakeHost({
    "events.subscribe": () => ({ subscriptionId: "sub-1" }),
    "ssh.list": () => ({ items: sshStore }),
    "shell.list": () => ({ items: shellStore }),
    "shell.open": () => {
      const session = sampleShellSession({
        id: `shell-session-${shellStore.length + 1}`,
        state: "connecting",
        cwd: "C:/Users",
      });
      shellStore = [...shellStore, session];
      return { session };
    },
    "shell.rename": (params: RenameShellSessionParams) => {
      renamedShell.push(params);
      const existing = shellStore.find((session) => session.id === params.sessionId);
      if (existing === undefined) {
        throw { code: "notFound", message: "shell session was not found" };
      }
      const session = { ...existing, title: params.title.trim() };
      shellStore = shellStore.map((item) => (item.id === session.id ? session : item));
      return { session };
    },
    "ssh.open": (params: OpenSshSessionParams) => {
      openedSsh.push(params);
      const session = sampleSshSession({
        id: `ssh-session-${sshStore.length + 1}`,
        hostId: params.hostId,
        hostName: hosts.find((item) => item.id === params.hostId)?.name ?? "示例服务器",
        state: "connecting",
      });
      sshStore = [...sshStore, session];
      return { session };
    },
    "ssh.close": (params: CloseSshSessionParams) => {
      closedSsh.push(params.sessionId);
      sshStore = sshStore.filter((candidate) => candidate.id !== params.sessionId);
      return { accepted: true };
    },
    "sftp.sessions": () => ({ items: sftpStore }),
    "sftp.open": (params: OpenSftpSessionParams) => {
      openedSftp.push(params);
      const session = sampleSftpSession({
        id: `sftp-session-${sftpStore.length + 1}`,
        hostId: params.hostId,
        hostName: hosts.find((item) => item.id === params.hostId)?.name ?? "示例服务器",
        state: "connecting",
        homeDirectory: null,
      });
      sftpStore = [...sftpStore, session];
      return { session };
    },
    "sftp.close": (params: CloseSftpSessionParams) => {
      closedSftp.push(params.sessionId);
      sftpStore = sftpStore.filter((candidate) => candidate.id !== params.sessionId);
      return { accepted: true };
    },
    "hosts.list": () => {
      if (failHostsList > 0) {
        failHostsList -= 1;
        throw new Error("daemon busy");
      }
      return { items: hosts };
    },
  });

  return { host, openedSsh, closedSsh, openedSftp, closedSftp, renamedShell };
}

/** Number of upcoming hosts.list calls that should fail. */
let failHostsList = 0;

function testRouter(): Router {
  return createRouter({
    history: createMemoryHistory(),
    routes: [
      { path: "/projects", name: "projects", component: { template: "<div />" } },
      { path: "/runs", name: "runs", component: { template: "<div />" } },
      { path: "/hosts", name: "hosts", component: { template: "<div />" } },
      { path: "/console", name: "console", component: { template: "<div />" } },
      { path: "/ssh", name: "ssh", redirect: { name: "hosts" } },
      { path: "/files", name: "files", component: { template: "<div />" } },
      { path: "/settings", name: "settings", component: { template: "<div />" } },
    ],
  });
}

async function mountBar(router?: Router) {
  const resolved = router ?? testRouter();
  if (resolved.currentRoute.value.name == null) {
    await resolved.push({ name: "projects" });
  }
  await resolved.isReady();
  const wrapper = mount(WorkspaceTabBar, {
    attachTo: document.body,
    global: { plugins: [resolved] },
  });
  await flushPromises();
  return { wrapper, router: resolved };
}

type Mounted = Awaited<ReturnType<typeof mountBar>>;

async function openTabMenu(wrapper: Mounted["wrapper"], index = 0): Promise<void> {
  const tab = wrapper.findAll(".workspace-tab").at(index);
  await tab?.trigger("contextmenu", { clientX: 40, clientY: 60 });
  await flushPromises();
}

function menuItems(wrapper: Mounted["wrapper"]): string[] {
  return wrapper.findAll("[role='menuitem']").map((item) => item.text());
}

async function clickMenuItem(wrapper: Mounted["wrapper"], label: string): Promise<void> {
  const item = wrapper.findAll("[role='menuitem']").find((entry) => entry.text() === label);
  await item?.trigger("click");
  await flushPromises();
}

describe("WorkspaceTabBar", () => {
  beforeEach(() => {
    failHostsList = 0;
    window.localStorage.clear();
    document.body.innerHTML = "";
  });

  it("opens a local console from the plus button on the local strip", async () => {
    const fixtures = setup();
    const router = testRouter();
    await router.push({ name: "console" });
    const { wrapper } = await mountBar(router);

    await wrapper.get('[aria-label="新建本地控制台"]').trigger("click");
    await flushPromises();

    expect(router.currentRoute.value.name).toBe("console");
    expect(wrapper.text()).toContain("PowerShell");
    expect(fixtures.openedSsh).toEqual([]);
  });

  it("keeps local consoles off the SSH strip", async () => {
    setup([sampleSshSession({ hostName: "web-1" })], [], [], [sampleShellSession()]);
    const { wrapper } = await mountBar();

    const names = wrapper.findAll(".workspace-tab-name").map((node) => node.text());
    expect(names).toEqual(["web-1"]);
  });

  it("lists local consoles only on the console strip", async () => {
    setup([sampleSshSession({ hostName: "web-1" })], [], [], [sampleShellSession()]);
    const router = testRouter();
    await router.push({ name: "console" });
    const { wrapper } = await mountBar(router);

    const names = wrapper.findAll(".workspace-tab-name").map((node) => node.text());
    expect(names).toEqual(["PowerShell"]);
  });

  it("renders the strip even when no session is open", async () => {
    setup();
    const { wrapper } = await mountBar();

    expect(wrapper.get('[aria-label="工作区标签"]').element).toBeTruthy();
    expect(wrapper.find('[aria-label="新建会话"]').exists()).toBe(false);
    expect(wrapper.findAll(".workspace-tab")).toHaveLength(0);
  });

  it("shows the plus only on the console and terminal workspaces", async () => {
    setup();
    for (const name of ["projects", "runs", "settings"] as const) {
      const router = testRouter();
      await router.push({ name });
      const { wrapper } = await mountBar(router);
      expect(wrapper.find('[aria-label="新建会话"]').exists()).toBe(false);
      expect(wrapper.find('[aria-label="新建本地控制台"]').exists()).toBe(false);
      wrapper.unmount();
    }

    const ssh = testRouter();
    await ssh.push({ name: "hosts" });
    const remote = await mountBar(ssh);
    expect(remote.wrapper.find('[aria-label="新建会话"]').exists()).toBe(true);
    remote.wrapper.unmount();

    const consoleRouter = testRouter();
    await consoleRouter.push({ name: "console" });
    const local = await mountBar(consoleRouter);
    expect(local.wrapper.find('[aria-label="新建本地控制台"]').exists()).toBe(true);
    local.wrapper.unmount();
  });

  it("gives leftover titlebar space to the window drag region", async () => {
    setup();
    const { wrapper } = await mountBar();
    const sessions = wrapper.get(".workspace-sessions").element;
    const drag = wrapper.get(".workspace-drag");

    expect(sessions.contains(drag.element)).toBe(false);
    expect(drag.attributes("data-tauri-drag-region")).toBe("deep");
  });

  it("lists SSH and SFTP sessions in one strip", async () => {
    setup(
      [sampleSshSession({ hostName: "web-1" })],
      [sampleSftpSession({ id: "sftp-session-1", hostName: "files-1" })],
    );
    const { wrapper } = await mountBar();

    const names = wrapper.findAll(".workspace-tab-name").map((node) => node.text());
    expect(names).toEqual(["web-1", "files-1"]);
  });

  it("activates an SSH tab and navigates to the terminal", async () => {
    setup([sampleSshSession({ hostName: "web-1" })]);
    const { wrapper, router } = await mountBar();

    await wrapper.get('[role="tab"]').trigger("click");
    await flushPromises();

    expect(router.currentRoute.value.name).toBe("hosts");
    expect(wrapper.get(".workspace-tab").classes()).toContain("workspace-tab--active");
  });

  it("activates an SFTP tab on the terminal workspace", async () => {
    setup([], [sampleSftpSession({ hostName: "files-1" })]);
    const { wrapper, router } = await mountBar();

    await wrapper.get('[role="tab"]').trigger("click");
    await flushPromises();

    expect(router.currentRoute.value.name).toBe("hosts");
    expect(wrapper.get(".workspace-tab").classes()).toContain("workspace-tab--active");
  });

  it("closes a session from the tab", async () => {
    const fixtures = setup([sampleSshSession()]);
    const { wrapper } = await mountBar();

    await wrapper.get('[aria-label="关闭会话 示例服务器"]').trigger("click");
    await flushPromises();

    expect(fixtures.closedSsh).toEqual(["ssh-session-1"]);
    expect(wrapper.findAll(".workspace-tab")).toHaveLength(0);
  });

  it("renames a local console from a double-click on the tab", async () => {
    const fixtures = setup([], [], [], [sampleShellSession()]);
    const router = testRouter();
    await router.push({ name: "console" });
    const { wrapper } = await mountBar(router);

    await wrapper.get(".workspace-tab-main").trigger("dblclick");
    await flushPromises();
    const input = wrapper.get(".workspace-tab-rename-input");
    await input.setValue("构建机");
    await input.trigger("keydown", { key: "Enter" });
    await flushPromises();

    expect(fixtures.renamedShell).toEqual([{ sessionId: "shell-session-1", title: "构建机" }]);
    expect(wrapper.get(".workspace-tab-name").text()).toBe("构建机");
    expect(wrapper.find(".workspace-tab-rename-input").exists()).toBe(false);
  });

  it("cancels a local console rename on Escape", async () => {
    setup([], [], [], [sampleShellSession()]);
    const router = testRouter();
    await router.push({ name: "console" });
    const { wrapper } = await mountBar(router);

    await wrapper.get(".workspace-tab-main").trigger("dblclick");
    await wrapper.get(".workspace-tab-rename-input").setValue("临时名");
    await wrapper.get(".workspace-tab-rename-input").trigger("keydown", { key: "Escape" });
    await flushPromises();

    expect(wrapper.get(".workspace-tab-name").text()).toBe("PowerShell");
    expect(wrapper.find(".workspace-tab-rename-input").exists()).toBe(false);
  });

  it("does not rename an SSH tab from a double-click", async () => {
    setup([sampleSshSession({ hostName: "web-1" })]);
    const { wrapper } = await mountBar();

    await wrapper.get(".workspace-tab-main").trigger("dblclick");
    await flushPromises();

    expect(wrapper.find(".workspace-tab-rename-input").exists()).toBe(false);
    expect(wrapper.get(".workspace-tab-name").text()).toBe("web-1");
  });

  it("closes a tab with a middle click", async () => {
    const fixtures = setup([sampleSshSession()]);
    const { wrapper } = await mountBar();

    await wrapper.get(".workspace-tab").trigger("auxclick", { button: 1 });
    await flushPromises();

    expect(fixtures.closedSsh).toEqual(["ssh-session-1"]);
  });
});

describe("WorkspaceTabBar new session picker", () => {
  beforeEach(() => {
    window.localStorage.clear();
    document.body.innerHTML = "";
  });

  it("does not offer a local console in the SSH plus menu", async () => {
    setup();
    const router = testRouter();
    await router.push({ name: "hosts" });
    const { wrapper } = await mountBar(router);

    await wrapper.get('[aria-label="新建会话"]').trigger("click");
    await flushPromises();

    expect(wrapper.text()).not.toContain("本地控制台");
  });

  it("opens an SSH session from the plus menu", async () => {
    const fixtures = setup([], [], [sampleHost()]);
    const router = testRouter();
    await router.push({ name: "hosts" });
    const { wrapper } = await mountBar(router);

    await wrapper.get('[aria-label="新建会话"]').trigger("click");
    await flushPromises();

    expect(wrapper.text()).toContain("示例服务器");
    const hostButton = wrapper
      .findAll('[role="menuitem"]')
      .find((item) => item.text().includes("示例服务器"));
    await hostButton?.trigger("click");
    await flushPromises();

    expect(fixtures.openedSsh).toEqual([{ hostId: "host-1", cols: 120, rows: 30 }]);
    expect(router.currentRoute.value.name).toBe("hosts");
  });

  it("opens an SFTP session from the plus menu files action", async () => {
    const fixtures = setup([], [], [sampleHost()]);
    const router = testRouter();
    await router.push({ name: "hosts" });
    const { wrapper } = await mountBar(router);

    await wrapper.get('[aria-label="新建会话"]').trigger("click");
    await flushPromises();
    await wrapper.get('[aria-label="打开「示例服务器」的文件管理"]').trigger("click");
    await flushPromises();

    expect(fixtures.openedSftp).toEqual([{ hostId: "host-1" }]);
    expect(router.currentRoute.value.name).toBe("hosts");
  });

  it("clears picker search on the first Escape before closing", async () => {
    setup([], [], [sampleHost()]);
    const router = testRouter();
    await router.push({ name: "hosts" });
    const { wrapper } = await mountBar(router);

    await wrapper.get(".workspace-add-button").trigger("click");
    await flushPromises();
    const search = wrapper.get("#workspace-host-search");
    await search.setValue("示例");
    await flushPromises();
    expect((search.element as HTMLInputElement).value).toBe("示例");

    document.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
    await flushPromises();
    expect(wrapper.find(".workspace-picker").exists()).toBe(true);
    expect((wrapper.get("#workspace-host-search").element as HTMLInputElement).value).toBe("");

    document.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
    await flushPromises();
    expect(wrapper.find(".workspace-picker").exists()).toBe(false);
  });

  it("shows a picker load failure with a retry instead of an empty list", async () => {
    setup([], [], [sampleHost()]);
    failHostsList = 1;
    const router = testRouter();
    await router.push({ name: "hosts" });
    const { wrapper } = await mountBar(router);

    await wrapper.get('[aria-label="新建会话"]').trigger("click");
    await flushPromises();
    expect(wrapper.text()).toContain("加载主机列表失败");
    expect(wrapper.find(".picker-host").exists()).toBe(false);

    const retry = wrapper.findAll("button").find((button) => button.text() === "重试");
    await retry?.trigger("click");
    await flushPromises();
    expect(wrapper.text()).not.toContain("加载主机列表失败");
    expect(wrapper.find(".picker-host").exists()).toBe(true);
  });

  it("opens the tab menu from the keyboard with Shift+F10", async () => {
    setup([sampleSshSession()]);
    const router = testRouter();
    await router.push({ name: "hosts" });
    const { wrapper } = await mountBar(router);

    await wrapper.get(".workspace-tab-main").trigger("keydown", { key: "F10", shiftKey: true });
    await flushPromises();
    expect(menuItems(wrapper)).toContain("文件管理");
  });

  it("sends an empty picker to the hosts page", async () => {
    setup();
    const router = testRouter();
    await router.push({ name: "hosts" });
    const { wrapper } = await mountBar(router);

    await wrapper.get('[aria-label="新建会话"]').trigger("click");
    await flushPromises();
    expect(wrapper.text()).toContain("还没有登记主机");

    await clickMenuItem(wrapper, "管理主机…");
    expect(router.currentRoute.value.name).toBe("hosts");
  });

  it("opens the hosts drawer from 管理主机… when a session is already open", async () => {
    setup([sampleSshSession({ hostName: "web-1" })]);
    const router = testRouter();
    await router.push({ name: "hosts" });
    const { wrapper } = await mountBar(router);
    const drawer = useHostsDrawerStore();

    await wrapper.get('[aria-label="新建会话"]').trigger("click");
    await flushPromises();
    await clickMenuItem(wrapper, "管理主机…");

    expect(drawer.open).toBe(true);
    expect(router.currentRoute.value.name).toBe("hosts");
  });
});

describe("WorkspaceTabBar tab menu", () => {
  beforeEach(() => {
    window.localStorage.clear();
    document.body.innerHTML = "";
  });

  it("offers a reconnect to a session that failed", async () => {
    setup([sampleSshSession({ state: "failed", error: "认证失败" })]);
    const { wrapper } = await mountBar();

    await openTabMenu(wrapper);

    expect(menuItems(wrapper)).toEqual(["连接", "复制", "文件管理", "关闭"]);
  });

  it("has nothing to reconnect while the session is live", async () => {
    setup([sampleSshSession({ state: "connected" })]);
    const { wrapper } = await mountBar();

    await openTabMenu(wrapper);

    expect(menuItems(wrapper)).toEqual(["复制", "文件管理", "关闭"]);
  });

  it("duplicates a tab onto the same host and leaves the original alone", async () => {
    const fixtures = setup([sampleSshSession({ state: "connected" })]);
    const { wrapper } = await mountBar();

    await openTabMenu(wrapper);
    await clickMenuItem(wrapper, "复制");

    expect(fixtures.openedSsh).toEqual([{ hostId: "host-1", cols: 120, rows: 30 }]);
    expect(fixtures.closedSsh).toEqual([]);
    expect(wrapper.findAll(".workspace-tab")).toHaveLength(2);
  });

  it("reconnects in place instead of stacking up another failed tab", async () => {
    const fixtures = setup([sampleSshSession({ state: "failed", error: "认证失败" })]);
    const { wrapper } = await mountBar();

    await openTabMenu(wrapper);
    await clickMenuItem(wrapper, "连接");

    expect(fixtures.openedSsh).toHaveLength(1);
    expect(fixtures.openedSsh[0]?.hostId).toBe("host-1");
    expect(fixtures.closedSsh).toEqual(["ssh-session-1"]);
    expect(wrapper.findAll(".workspace-tab")).toHaveLength(1);
  });

  it("opens the file manager at the terminal's last known directory", async () => {
    const fixtures = setup([sampleSshSession({ state: "connected" })]);
    const { wrapper, router } = await mountBar();
    useSshSessionsStore().noteTitle("ssh-session-1", "root@web: /var/www/html");

    await openTabMenu(wrapper);
    await clickMenuItem(wrapper, "文件管理");

    const sftpOpens = fixtures.host.calls.filter((call) => call.method === "sftp.open");
    expect(sftpOpens).toEqual([{ method: "sftp.open", params: { hostId: "host-1" } }]);
    expect(router.currentRoute.value.name).toBe("hosts");
  });

  it("renames a local console from the tab menu", async () => {
    const fixtures = setup([], [], [], [sampleShellSession({ state: "connected" })]);
    const router = testRouter();
    await router.push({ name: "console" });
    const { wrapper } = await mountBar(router);

    await openTabMenu(wrapper);
    expect(menuItems(wrapper)).toEqual(["复制", "重命名", "关闭"]);
    await clickMenuItem(wrapper, "重命名");
    await wrapper.get(".workspace-tab-rename-input").setValue("日志机");
    await wrapper.get(".workspace-tab-rename-input").trigger("blur");
    await flushPromises();

    expect(fixtures.renamedShell).toEqual([{ sessionId: "shell-session-1", title: "日志机" }]);
    expect(wrapper.get(".workspace-tab-name").text()).toBe("日志机");
  });

  it("opens a terminal from an SFTP tab", async () => {
    const fixtures = setup([], [sampleSftpSession({ state: "connected" })]);
    const { wrapper, router } = await mountBar();

    await openTabMenu(wrapper);
    expect(menuItems(wrapper)).toEqual(["复制", "打开终端", "关闭"]);
    await clickMenuItem(wrapper, "打开终端");

    expect(fixtures.openedSsh).toEqual([{ hostId: "host-1", cols: 120, rows: 30 }]);
    expect(router.currentRoute.value.name).toBe("hosts");
  });

  it("reconnects a failed file tab in place", async () => {
    const fixtures = setup([], [sampleSftpSession({ state: "failed", error: "handshake failed" })]);
    const { wrapper } = await mountBar();

    await openTabMenu(wrapper);
    expect(menuItems(wrapper)).toEqual(["连接", "复制", "打开终端", "关闭"]);
    await clickMenuItem(wrapper, "连接");

    expect(fixtures.openedSftp).toEqual([{ hostId: "host-1" }]);
    expect(fixtures.closedSftp).toEqual(["sftp-session-1"]);
    expect(wrapper.findAll(".workspace-tab")).toHaveLength(1);
  });

  it("duplicates a file tab onto the same host", async () => {
    const fixtures = setup([], [sampleSftpSession({ state: "connected" })]);
    const { wrapper } = await mountBar();

    await openTabMenu(wrapper);
    await clickMenuItem(wrapper, "复制");

    expect(fixtures.openedSftp).toEqual([{ hostId: "host-1" }]);
    expect(fixtures.closedSftp).toEqual([]);
    expect(wrapper.findAll(".workspace-tab")).toHaveLength(2);
  });
});

describe("WorkspaceTabBar palette", () => {
  beforeEach(() => {
    window.localStorage.clear();
    document.body.innerHTML = "";
  });

  it("offers colour schemes on local and SSH strips", async () => {
    setup();
    const sshRouter = testRouter();
    await sshRouter.push({ name: "hosts" });
    const remote = await mountBar(sshRouter);
    expect(remote.wrapper.get('[aria-label="终端配色"]').attributes("title")).toBe("配色：跟随界面");
    remote.wrapper.unmount();

    const localRouter = testRouter();
    await localRouter.push({ name: "console" });
    const local = await mountBar(localRouter);
    expect(local.wrapper.get('[aria-label="终端配色"]').attributes("title")).toBe("配色：跟随界面");
  });

  it("applies a named scheme and remembers it on the button", async () => {
    setup();
    const router = testRouter();
    await router.push({ name: "console" });
    const { wrapper } = await mountBar(router);

    await wrapper.get('[aria-label="终端配色"]').trigger("click");
    await flushPromises();
    expect(wrapper.text()).toContain("本地控制台配色");
    expect(wrapper.text()).toContain("跟随界面");
    expect(wrapper.text()).toContain("Linux");
    expect(wrapper.text()).toContain("Welcome to Ubuntu");
    expect(wrapper.text()).toContain("日志着色");

    const campbell = wrapper.findAll("button").find((button) => button.text().includes("Campbell"));
    await campbell?.trigger("click");
    await flushPromises();

    expect(wrapper.get('[aria-label="终端配色"]').attributes("title")).toBe("配色：Campbell");
  });

  it("applies the Linux MOTD scheme from the SSH strip", async () => {
    setup();
    const router = testRouter();
    await router.push({ name: "hosts" });
    const { wrapper } = await mountBar(router);

    await wrapper.get('[aria-label="终端配色"]').trigger("click");
    await flushPromises();
    const linux = wrapper.findAll("button").find((button) => button.text().includes("Linux"));
    await linux?.trigger("click");
    await flushPromises();

    expect(wrapper.get('[aria-label="终端配色"]').attributes("title")).toBe("配色：Linux");
    expect(wrapper.text()).toContain("SSH 终端配色");
  });

  it("does not copy an SSH scheme onto the local strip", async () => {
    setup();
    const router = testRouter();
    await router.push({ name: "hosts" });
    const remote = await mountBar(router);
    await remote.wrapper.get('[aria-label="终端配色"]').trigger("click");
    await flushPromises();
    const linux = remote.wrapper.findAll("button").find((button) => button.text().includes("Linux"));
    await linux?.trigger("click");
    await flushPromises();
    remote.wrapper.unmount();

    await router.push({ name: "console" });
    const local = await mountBar(router);
    expect(local.wrapper.get('[aria-label="终端配色"]').attributes("title")).toBe("配色：跟随界面");
  });

  it("closes the palette dialog on Escape", async () => {
    setup();
    const router = testRouter();
    await router.push({ name: "console" });
    const { wrapper } = await mountBar(router);
    await wrapper.get('[aria-label="终端配色"]').trigger("click");
    expect(wrapper.find("[role='dialog']").exists()).toBe(true);

    document.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
    await flushPromises();
    expect(wrapper.find("[role='dialog']").exists()).toBe(false);
  });
});

describe("WorkspaceTabBar shortcuts", () => {
  beforeEach(() => {
    window.localStorage.clear();
    document.body.innerHTML = "";
  });

  async function mountTerminalBar(name: "console" | "hosts" = "console") {
    const router = testRouter();
    await router.push({ name });
    return mountBar(router);
  }

  it("hides the shortcut entry off the terminal views", async () => {
    setup();
    for (const name of ["projects", "runs", "settings"] as const) {
      const router = testRouter();
      await router.push({ name });
      const { wrapper } = await mountBar(router);
      expect(wrapper.find('[aria-label="终端快捷键"]').exists()).toBe(false);
      wrapper.unmount();
    }
  });

  it("shows the shortcut entry on the local console and the SSH terminal", async () => {
    setup();
    for (const name of ["console", "hosts"] as const) {
      const { wrapper } = await mountTerminalBar(name);
      expect(wrapper.find('[aria-label="终端快捷键"]').exists()).toBe(true);
      wrapper.unmount();
    }
  });

  it("shows the default bindings and opens the settings dialog", async () => {
    setup();
    const { wrapper } = await mountTerminalBar();

    expect(wrapper.get('[aria-label="终端快捷键"]').attributes("title")).toBe(
      "选中即复制 · 右击粘贴 · Ctrl+C 中断",
    );
    await wrapper.get('[aria-label="终端快捷键"]').trigger("click");
    await flushPromises();

    expect(wrapper.text()).toContain("终端快捷键");
    expect(wrapper.text()).toContain("选中即复制");
    expect(wrapper.text()).toContain("命令补全");
    expect(wrapper.text()).toContain("Ctrl+F");
    const copyOnSelect = wrapper.findAll("input[type='checkbox']").at(0);
    expect((copyOnSelect?.element as HTMLInputElement | undefined)?.checked).toBe(true);
  });

  it("persists a binding change and reflects it on the button", async () => {
    setup();
    const { wrapper } = await mountTerminalBar();

    await wrapper.get('[aria-label="终端快捷键"]').trigger("click");
    const copyOnSelect = wrapper.findAll("input[type='checkbox']").at(0);
    await copyOnSelect?.setValue(false);
    await flushPromises();

    expect(wrapper.get('[aria-label="终端快捷键"]').attributes("title")).toBe(
      "未设置复制 · 右击粘贴 · Ctrl+C 中断",
    );
  });

  it("closes the shortcuts dialog on Escape", async () => {
    setup();
    const { wrapper } = await mountTerminalBar();
    await wrapper.get('[aria-label="终端快捷键"]').trigger("click");
    expect(wrapper.find("[role='dialog']").exists()).toBe(true);

    document.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
    await flushPromises();
    expect(wrapper.find("[role='dialog']").exists()).toBe(false);
  });

  it("closes the shortcuts dialog when leaving the terminal", async () => {
    setup();
    const { wrapper, router } = await mountTerminalBar();
    await wrapper.get('[aria-label="终端快捷键"]').trigger("click");
    expect(wrapper.find("[role='dialog']").exists()).toBe(true);

    await router.push({ name: "projects" });
    await flushPromises();
    expect(wrapper.find('[aria-label="终端快捷键"]').exists()).toBe(false);
    expect(wrapper.find("[role='dialog']").exists()).toBe(false);
  });

  it("shows the hosts drawer button on the remote strip when a session is open", async () => {
    setup([sampleSshSession({ hostName: "web-1" })]);
    const router = testRouter();
    await router.push({ name: "hosts" });
    const { wrapper } = await mountBar(router);

    const trigger = wrapper.get("[data-hosts-drawer-trigger]");
    expect(trigger.text()).toContain("主机");
    expect(trigger.attributes("aria-expanded")).toBe("false");
    expect(trigger.attributes("aria-controls")).toBe("hosts-drawer");
  });

  it("keeps the hosts action in the workspace actions group", async () => {
    setup([sampleSshSession({ hostName: "web-1" })]);
    const router = testRouter();
    await router.push({ name: "hosts" });
    const { wrapper } = await mountBar(router);

    const actions = wrapper.get(".workspace-actions");
    expect(actions.find("[data-hosts-drawer-trigger]").exists()).toBe(true);
    expect(actions.find('[aria-label="\u7ec8\u7aef\u914d\u8272"]').exists()).toBe(true);
    expect(actions.find('[aria-label="\u7ec8\u7aef\u5feb\u6377\u952e"]').exists()).toBe(true);
    expect(actions.element.contains(actions.get("[data-hosts-drawer-trigger]").element)).toBe(true);
  });

  it("hides the hosts drawer button on the local console strip", async () => {
    setup([sampleSshSession({ hostName: "web-1" })], [], [], [sampleShellSession()]);
    const router = testRouter();
    await router.push({ name: "console" });
    const { wrapper } = await mountBar(router);

    expect(wrapper.find("[data-hosts-drawer-trigger]").exists()).toBe(false);
  });

  it("hides the hosts drawer button when no remote session is open", async () => {
    setup();
    const router = testRouter();
    await router.push({ name: "hosts" });
    const { wrapper } = await mountBar(router);

    expect(wrapper.find("[data-hosts-drawer-trigger]").exists()).toBe(false);
  });

  it("toggles the hosts drawer store from the tab-bar button", async () => {
    setup([sampleSshSession({ hostName: "web-1" })]);
    const router = testRouter();
    await router.push({ name: "hosts" });
    const { wrapper } = await mountBar(router);
    const drawer = useHostsDrawerStore();

    expect(drawer.open).toBe(false);
    await wrapper.get("[data-hosts-drawer-trigger]").trigger("click");
    await flushPromises();
    expect(drawer.open).toBe(true);
    expect(wrapper.get("[data-hosts-drawer-trigger]").attributes("aria-expanded")).toBe("true");

    await wrapper.get("[data-hosts-drawer-trigger]").trigger("click");
    await flushPromises();
    expect(drawer.open).toBe(false);
    expect(wrapper.get("[data-hosts-drawer-trigger]").attributes("aria-expanded")).toBe("false");
  });

  it("closes the hosts drawer store when leaving the hosts route", async () => {
    setup([sampleSshSession({ hostName: "web-1" })]);
    const router = testRouter();
    await router.push({ name: "hosts" });
    const { wrapper } = await mountBar(router);
    const drawer = useHostsDrawerStore();

    drawer.openDrawer();
    expect(drawer.open).toBe(true);

    await router.push({ name: "projects" });
    await flushPromises();
    expect(drawer.open).toBe(false);
    expect(wrapper.find("[data-hosts-drawer-trigger]").exists()).toBe(false);
  });

});
