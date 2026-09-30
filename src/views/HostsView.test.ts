import { flushPromises, mount } from "@vue/test-utils";
import { describe, expect, it, vi } from "vitest";
import { createMemoryHistory, createRouter, type Router } from "vue-router";

import type {
  CreateHostParams,
  Host,
  ListHostsParams,
  OpenSshSessionParams,
} from "../api/generated";
import {
  installFakeHost,
  sampleHost,
  sampleProcessWatch,
  sampleSshSession,
  type FakeHost,
} from "../test/harness";
import { useHostsDrawerStore } from "../stores/hostsDrawer";
import { useUiStore } from "../stores/ui";
import HostsView from "./HostsView.vue";

interface HostFixtures {
  host: FakeHost;
  created: CreateHostParams[];
  deleted: string[];
  opened: OpenSshSessionParams[];
}

function setup(items: Host[]): HostFixtures {
  const created: CreateHostParams[] = [];
  const deleted: string[] = [];
  const opened: OpenSshSessionParams[] = [];
  let store = [...items];

  const host = installFakeHost({
    "events.subscribe": () => ({ subscriptionId: "sub-1" }),
    "ssh.list": () => ({ items: [] }),
    "shell.list": () => ({ items: [] }),
    "hosts.list": (params: ListHostsParams) => {
      const query = params.query?.toLocaleLowerCase() ?? null;
      const filtered =
        query === null
          ? store
          : store.filter(
              (candidate) =>
                candidate.name.toLocaleLowerCase().includes(query) ||
                candidate.address.includes(query),
            );
      return { items: filtered };
    },
    "hosts.create": (params: CreateHostParams) => {
      created.push(params);
      const record = sampleHost({
        id: `host-${store.length + 1}`,
        name: params.name,
        address: params.address,
        port: params.port,
        username: params.username,
        authMethod: params.authMethod,
        hasSecret: params.secret !== null,
      });
      store = [...store, record];
      return { host: record };
    },
    "hosts.delete": (params: { hostId: string }) => {
      deleted.push(params.hostId);
      store = store.filter((candidate) => candidate.id !== params.hostId);
      return { deleted: true };
    },
    "ssh.listProcessWatches": () => ({ items: [] }),
    "ssh.open": (params: OpenSshSessionParams) => {
      opened.push(params);
      return { session: sampleSshSession({ hostId: params.hostId, state: "connecting" }) };
    },
  });

  return { host, created, deleted, opened };
}

function testRouter(): Router {
  return createRouter({
    history: createMemoryHistory(),
    routes: [
      { path: "/", name: "hosts", component: { template: "<div />" } },
      { path: "/ssh", name: "ssh", component: { template: "<div />" } },
    ],
  });
}

async function mountView(router: Router) {
  const wrapper = mount(HostsView, {
    attachTo: document.body,
    global: {
      plugins: [router],
      stubs: { SshWorkspace: { template: '<div class="ssh-workspace-stub" />' } },
    },
  });
  await flushPromises();
  return wrapper;
}


type View = Awaited<ReturnType<typeof mountView>>;

/** Opens a fullscreen row's overflow menu (文件 / 编辑 / 删除). */
async function openHostMenu(wrapper: View, index = 0): Promise<void> {
  const triggers = wrapper.findAll(".actions-cell [aria-haspopup='menu']");
  const trigger = triggers.at(index);
  expect(trigger).toBeTruthy();
  await trigger!.trigger("click");
  await flushPromises();
}

function hostMenuItems(wrapper: View): string[] {
  return wrapper.findAll("[role='menuitem']").map((item) => item.text());
}

async function clickHostMenuItem(wrapper: View, label: string): Promise<void> {
  const item = wrapper.findAll("[role='menuitem']").find((entry) => entry.text() === label);
  expect(item).toBeTruthy();
  await item!.trigger("click");
  await flushPromises();
}

describe("HostsView", () => {
  it("lists hosts with their endpoint and auth method", async () => {
    setup([
      sampleHost(),
      sampleHost({
        id: "host-2",
        name: "跳板机",
        address: "10.0.0.5",
        port: 2222,
        authMethod: "privateKey",
        group: "生产",
        tags: [],
      }),
    ]);
    const wrapper = await mountView(testRouter());

    expect(wrapper.text()).toContain("示例服务器");
    expect(wrapper.text()).toContain("192.168.1.10:22");
    expect(wrapper.text()).toContain("跳板机");
    expect(wrapper.text()).toContain("10.0.0.5:2222");
    expect(wrapper.text()).toContain("私钥");
    expect(wrapper.text()).toContain("生产");
  });

  it("creates a host through the dialog", async () => {
    const fixtures = setup([]);
    const wrapper = await mountView(testRouter());

    await wrapper.get("button.button--primary").trigger("click");
    await flushPromises();

    await wrapper.get("#host-name").setValue("新服务器");
    await wrapper.get("#host-address").setValue("203.0.113.7");
    await wrapper.get("#host-username").setValue("deploy");
    await wrapper.get("#host-secret").setValue("s3cret");
    await wrapper.get("form.dialog").trigger("submit");
    await flushPromises();

    expect(fixtures.created).toHaveLength(1);
    expect(fixtures.created[0]).toMatchObject({
      name: "新服务器",
      address: "203.0.113.7",
      port: 22,
      username: "deploy",
      authMethod: "password",
      secret: "s3cret",
      // Left blank: no sudo password is stored, none is sent.
      sudoSecret: null,
    });
    expect(wrapper.text()).toContain("新服务器");
  });

  it("stores an optional sudo password alongside the login secret", async () => {
    const fixtures = setup([]);
    const wrapper = await mountView(testRouter());

    await wrapper.get("button.button--primary").trigger("click");
    await flushPromises();

    await wrapper.get("#host-name").setValue("需要提权");
    await wrapper.get("#host-address").setValue("203.0.113.8");
    await wrapper.get("#host-username").setValue("deploy");
    await wrapper.get("#host-secret").setValue("s3cret");
    await wrapper.get("#host-sudo-secret").setValue("sud0 pa$$");
    await wrapper.get("form.dialog").trigger("submit");
    await flushPromises();

    expect(fixtures.created).toHaveLength(1);
    expect(fixtures.created[0]).toMatchObject({
      username: "deploy",
      secret: "s3cret",
      sudoSecret: "sud0 pa$$",
    });
  });

  it("refuses a sudo password with a control character before it reaches the daemon", async () => {
    const fixtures = setup([]);
    const wrapper = await mountView(testRouter());

    await wrapper.get("button.button--primary").trigger("click");
    await flushPromises();

    await wrapper.get("#host-name").setValue("控制字符");
    await wrapper.get("#host-address").setValue("203.0.113.9");
    await wrapper.get("#host-username").setValue("deploy");
    // A pasted BEL survives the input (browsers only strip line breaks).
    await wrapper.get("#host-sudo-secret").setValue("first\u0007second");
    await wrapper.get("form.dialog").trigger("submit");
    await flushPromises();

    expect(fixtures.created).toHaveLength(0);
    expect(wrapper.text()).toContain("sudo 密码不能包含换行或控制字符");
  });

  it("offers to clear a stored sudo password when editing", async () => {
    const updated: Array<{ hostId: string; sudoSecret: string | null; clearSudoSecret: boolean }> =
      [];
    const fixtures = setup([sampleHost({ hasSudoSecret: true })]);
    fixtures.host.setHandlers({
      "hosts.update": (params: {
        hostId: string;
        sudoSecret: string | null;
        clearSudoSecret: boolean;
      }) => {
        updated.push(params);
        return { host: sampleHost({ hasSudoSecret: false }) };
      },
    });
    const wrapper = await mountView(testRouter());

    await openHostMenu(wrapper);
    await clickHostMenuItem(wrapper, "编辑");

    expect(wrapper.get("#host-sudo-secret").attributes("placeholder")).toBe("留空保持不变");
    const clearBoxes = wrapper
      .findAll("label.clear-secret")
      .filter((label) => label.text().includes("sudo"));
    expect(clearBoxes).toHaveLength(1);
    await clearBoxes[0]!.get("input").setValue(true);
    await wrapper.get("form.dialog").trigger("submit");
    await flushPromises();

    expect(updated).toHaveLength(1);
    expect(updated[0]).toMatchObject({ hostId: "host-1", sudoSecret: null, clearSudoSecret: true });
  });

  it("reveals the stored password and sudo password on demand", async () => {
    const fixtures = setup([sampleHost({ hasSecret: true, hasSudoSecret: true })]);
    fixtures.host.setHandlers({
      "hosts.revealSecret": (params: { hostId: string; kind: "login" | "sudo" }) => ({
        secret: params.kind === "login" ? "l0gin pa$$" : "sud0 pa$$",
      }),
    });
    const wrapper = await mountView(testRouter());

    await openHostMenu(wrapper);
    await clickHostMenuItem(wrapper, "编辑");

    const reveal = wrapper
      .findAll("button")
      .find((button) => button.attributes("aria-label") === "显示密码");
    await reveal?.trigger("click");
    await flushPromises();

    const secretInput = wrapper.get("#host-secret");
    expect(secretInput.attributes("type")).toBe("text");
    expect((secretInput.element as HTMLInputElement).value).toBe("l0gin pa$$");

    const revealSudo = wrapper
      .findAll("button")
      .find((button) => button.attributes("aria-label") === "显示 sudo 密码");
    await revealSudo?.trigger("click");
    await flushPromises();

    const sudoInput = wrapper.get("#host-sudo-secret");
    expect(sudoInput.attributes("type")).toBe("text");
    expect((sudoInput.element as HTMLInputElement).value).toBe("sud0 pa$$");

    // Hiding masks the field again without dropping what is in it.
    await reveal?.trigger("click");
    expect(wrapper.get("#host-secret").attributes("type")).toBe("password");
    expect((wrapper.get("#host-secret").element as HTMLInputElement).value).toBe("l0gin pa$$");
  });

  it("keeps connect visible and stashes secondary actions in a row menu", async () => {
    setup([sampleHost()]);
    const wrapper = await mountView(testRouter());

    expect(wrapper.find(".actions-cell .button--primary").text()).toContain("连接");
    expect(wrapper.findAll(".actions-cell button").some((b) => b.text() === "文件")).toBe(false);
    expect(wrapper.findAll(".actions-cell button").some((b) => b.text() === "编辑")).toBe(false);
    expect(wrapper.findAll(".actions-cell button").some((b) => b.text() === "删除")).toBe(false);

    await openHostMenu(wrapper);
    expect(hostMenuItems(wrapper)).toEqual(["文件", "编辑", "删除"]);
  });

  it("opens a session and stays on the hosts workspace", async () => {
    const fixtures = setup([sampleHost()]);
    const router = testRouter();
    const wrapper = await mountView(router);

    expect(wrapper.find(".hosts-table").exists()).toBe(true);
    expect(wrapper.find(".host-list").exists()).toBe(false);
    expect(wrapper.text()).toContain("名称");
    expect(wrapper.text()).toContain("地址");
    expect(wrapper.find(".hosts-workspace-chrome").exists()).toBe(false);

    const connectButton = wrapper
      .findAll("button")
      .find((button) => button.text() === "连接");
    await connectButton?.trigger("click");
    await flushPromises();

    expect(fixtures.opened).toHaveLength(1);
    expect(fixtures.opened[0]?.hostId).toBe("host-1");
    expect(router.currentRoute.value.name).toBe("hosts");
    expect(wrapper.find(".hosts-workspace-chrome").exists()).toBe(false);
    expect(wrapper.find(".hosts-workspace").exists()).toBe(true);
    expect(wrapper.find(".hosts-registry-page").exists()).toBe(false);
    expect(wrapper.find(".hosts-drawer").exists()).toBe(false);
    expect(wrapper.find(".hosts-table").exists()).toBe(false);
  });

  it("opens the host drawer while a session is active", async () => {
    const fixtures = setup([sampleHost()]);
    fixtures.host.setHandlers({
      "ssh.list": () => ({
        items: [sampleSshSession({ hostId: "host-1", state: "connected" })],
      }),
    });
    const wrapper = await mountView(testRouter());

    expect(wrapper.find(".hosts-workspace-chrome").exists()).toBe(false);
    expect(wrapper.find(".hosts-workspace").exists()).toBe(true);
    expect(wrapper.find(".hosts-drawer").exists()).toBe(false);
    expect(wrapper.find(".hosts-table").exists()).toBe(false);

    useHostsDrawerStore().openDrawer();
    await flushPromises();

    expect(wrapper.find(".hosts-drawer").exists()).toBe(true);
    expect(wrapper.find(".hosts-table").exists()).toBe(false);
    expect(wrapper.find(".host-list").exists()).toBe(true);
    expect(wrapper.find(".host-row").exists()).toBe(true);
    expect(wrapper.text()).toContain("连接");
    expect(wrapper.text()).toContain("示例服务器");
    expect(wrapper.text()).toContain("主机列表");
  });

  it("closes the host drawer via backdrop, Escape, and after connect", async () => {
    const fixtures = setup([sampleHost()]);
    fixtures.host.setHandlers({
      "ssh.list": () => ({
        items: [sampleSshSession({ hostId: "host-1", state: "connected" })],
      }),
    });
    const wrapper = await mountView(testRouter());

    const openHosts = () => {
      useHostsDrawerStore().openDrawer();
    };

    openHosts();
    await flushPromises();
    expect(wrapper.find(".hosts-drawer").exists()).toBe(true);

    await wrapper.find(".hosts-drawer-backdrop").trigger("click");
    await flushPromises();
    expect(wrapper.find(".hosts-drawer").exists()).toBe(false);

    openHosts();
    await flushPromises();
    await new Promise((resolve) => window.setTimeout(resolve, 0));
    document.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
    await flushPromises();
    expect(wrapper.find(".hosts-drawer").exists()).toBe(false);

    openHosts();
    await flushPromises();
    // Drawer uses compact host-connect button (sibling of 文件), not the wide table actions.
    const connectBtn = wrapper.find(".host-connect");
    expect(connectBtn.exists()).toBe(true);
    expect(connectBtn.text()).toContain("连接");
    await connectBtn.trigger("click");
    await flushPromises();

    expect(fixtures.opened).toHaveLength(1);
    expect(wrapper.find(".hosts-drawer").exists()).toBe(false);
  });

  it("keeps the drawer open when Escape dismisses a nested confirm dialog", async () => {
    const fixtures = setup([sampleHost()]);
    fixtures.host.setHandlers({
      "ssh.list": () => ({
        items: [sampleSshSession({ hostId: "host-1", state: "connected" })],
      }),
    });
    const wrapper = await mountView(testRouter());

    useHostsDrawerStore().openDrawer();
    await flushPromises();
    expect(wrapper.find(".hosts-drawer").exists()).toBe(true);

    const deleteButton = wrapper.findAll("button").find((button) => button.text() === "删除");
    await deleteButton?.trigger("click");
    await flushPromises();
    expect(wrapper.find(".overlay").exists()).toBe(true);

    // ConfirmDialog listens on document (capture); dispatch there so it receives Escape.
    document.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
    await flushPromises();

    expect(wrapper.find(".overlay").exists()).toBe(false);
    expect(wrapper.find(".hosts-drawer").exists()).toBe(true);
    expect(useHostsDrawerStore().open).toBe(true);
  });

  it("clears drawer search on the first Escape before closing", async () => {
    const fixtures = setup([sampleHost()]);
    fixtures.host.setHandlers({
      "ssh.list": () => ({
        items: [sampleSshSession({ hostId: "host-1", state: "connected" })],
      }),
    });
    const wrapper = await mountView(testRouter());

    useHostsDrawerStore().openDrawer();
    await flushPromises();
    await new Promise((resolve) => window.setTimeout(resolve, 0));

    const search = wrapper.get("#host-search-drawer");
    await search.setValue("示例");
    await flushPromises();
    expect((search.element as HTMLInputElement).value).toBe("示例");

    (search.element as HTMLInputElement).focus();
    expect(document.activeElement).toBe(search.element);
    document.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
    await flushPromises();

    expect((search.element as HTMLInputElement).value).toBe("");
    expect(wrapper.find(".hosts-drawer").exists()).toBe(true);

    document.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
    await flushPromises();
    expect(wrapper.find(".hosts-drawer").exists()).toBe(false);
  });

  it("hides import/export in the compact drawer chrome", async () => {
    const fixtures = setup([sampleHost()]);
    fixtures.host.setHandlers({
      "ssh.list": () => ({
        items: [sampleSshSession({ hostId: "host-1", state: "connected" })],
      }),
    });
    const wrapper = await mountView(testRouter());
    useHostsDrawerStore().openDrawer();
    await flushPromises();

    const drawer = wrapper.get(".hosts-drawer");
    const labels = drawer.findAll("button").map((button) => button.text());
    expect(labels).not.toContain("导入");
    expect(labels).not.toContain("导出");
    expect(labels).not.toContain("导入 JSON");
    expect(labels).toContain("刷新");
    expect(labels).toContain("新增");
  });

  it("hides import in the drawer empty state", async () => {
    const fixtures = setup([]);
    fixtures.host.setHandlers({
      "ssh.list": () => ({
        items: [sampleSshSession({ hostId: "host-1", state: "connected" })],
      }),
    });
    const wrapper = await mountView(testRouter());
    useHostsDrawerStore().openDrawer();
    await flushPromises();

    const drawer = wrapper.get(".hosts-drawer");
    expect(drawer.text()).toContain("还没有登记主机");
    expect(drawer.text()).not.toContain("导入 JSON");
    expect(drawer.text()).not.toContain("也可导入");
    const labels = drawer.findAll("button").map((button) => button.text());
    expect(labels).not.toContain("导入");
    expect(labels).toContain("新增");
  });

  it("keeps the drawer open when Escape dismisses the host form", async () => {
    const fixtures = setup([sampleHost()]);
    fixtures.host.setHandlers({
      "ssh.list": () => ({
        items: [sampleSshSession({ hostId: "host-1", state: "connected" })],
      }),
    });
    const wrapper = await mountView(testRouter());
    useHostsDrawerStore().openDrawer();
    await flushPromises();

    const addButton = wrapper
      .findAll("button")
      .find((button) => button.text() === "新增");
    await addButton?.trigger("click");
    await flushPromises();
    expect(wrapper.find(".overlay").exists()).toBe(true);

    document.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
    await flushPromises();

    expect(wrapper.find(".overlay").exists()).toBe(false);
    expect(wrapper.find(".hosts-drawer").exists()).toBe(true);
  });

  it("forgets a recorded host key from the edit dialog", async () => {
    const forgotten: string[] = [];
    const fixtures = setup([sampleHost()]);
    fixtures.host.setHandlers({
      "hosts.forgetKey": (params: { hostId: string }) => {
        forgotten.push(params.hostId);
        return { forgotten: true };
      },
    });
    const wrapper = await mountView(testRouter());

    await openHostMenu(wrapper);
    await clickHostMenuItem(wrapper, "编辑");

    const forgetButton = wrapper
      .findAll("button")
      .find((button) => button.text() === "忘记已记住的主机密钥");
    await forgetButton?.trigger("click");
    await flushPromises();

    expect(forgotten).toEqual(["host-1"]);
    const ui = useUiStore();
    expect(ui.toasts.some((toast) => toast.message.includes("已忘记"))).toBe(true);
  });

  it("deletes a host after confirmation", async () => {
    const fixtures = setup([sampleHost()]);
    const wrapper = await mountView(testRouter());

    await openHostMenu(wrapper);
    await clickHostMenuItem(wrapper, "删除");

    const confirm = wrapper
      .findAll("button")
      .find((button) => button.classes().includes("button--danger") && button.text() === "删除");
    const dialogConfirm = wrapper
      .findAll(".dialog button")
      .find((button) => button.text() === "删除");
    await (dialogConfirm ?? confirm)?.trigger("click");
    await flushPromises();

    expect(fixtures.deleted).toEqual(["host-1"]);
    expect(wrapper.text()).toContain("还没有登记主机");
  });

  it("names the alerts the daemon will unwind when deleting a connected host", async () => {
    const fixtures = setup([sampleHost()]);
    fixtures.host.setHandlers({
      "ssh.list": () => ({
        items: [sampleSshSession({ hostId: "host-1", state: "connected" })],
      }),
      "ssh.listProcessWatches": () => ({
        items: [sampleProcessWatch({ label: "Nginx" })],
      }),
    });
    const wrapper = await mountView(testRouter());

    useHostsDrawerStore().openDrawer();
    await flushPromises();

    const deleteButton = wrapper
      .findAll("button")
      .find((button) => button.text() === "删除");
    await deleteButton?.trigger("click");
    await flushPromises();

    expect(wrapper.text()).toContain("Nginx");
    expect(wrapper.text()).toContain("会先从这台服务器卸下");

    const dialogConfirm = wrapper
      .findAll(".dialog button")
      .find((button) => button.text() === "删除");
    await dialogConfirm?.trigger("click");
    await flushPromises();

    expect(fixtures.deleted).toEqual(["host-1"]);
  });

  it("keeps the host and reports why when the daemon refuses the delete", async () => {
    const fixtures = setup([sampleHost()]);
    fixtures.host.setHandlers({
      "ssh.listProcessWatches": () => ({
        items: [sampleProcessWatch({ label: "Nginx" })],
      }),
      "hosts.delete": () => {
        throw {
          code: -32005,
          message:
            "this host still has process alerts deployed; open a terminal to it first so they can be removed",
        };
      },
    });
    const wrapper = await mountView(testRouter());

    await openHostMenu(wrapper);
    await clickHostMenuItem(wrapper, "删除");
    const dialogConfirm = wrapper
      .findAll(".dialog button")
      .find((button) => button.text() === "删除");
    await dialogConfirm?.trigger("click");
    await flushPromises();

    expect(fixtures.deleted).toEqual([]);
    const ui = useUiStore();
    expect(
      ui.toasts.some((toast) => toast.message.startsWith("删除失败：this host still has")),
    ).toBe(true);
  });

  it("warns that remote cron may remain when deleting without a live session", async () => {
    const fixtures = setup([sampleHost()]);
    fixtures.host.setHandlers({
      "ssh.listProcessWatches": () => ({
        items: [sampleProcessWatch({ label: "Nginx" })],
      }),
    });
    const wrapper = await mountView(testRouter());

    await openHostMenu(wrapper);
    await clickHostMenuItem(wrapper, "删除");

    expect(wrapper.text()).toContain("否则删除会被拒绝");
    expect(wrapper.text()).toContain("Nginx");
  });

  it("imports hosts from a JSON file after confirmation", async () => {
    const fixtures = setup([]);
    const wrapper = await mountView(testRouter());

    const file = new File(
      [
        JSON.stringify([
          {
            name: "imported",
            host: "203.0.113.10",
            port: 22,
            username: "ops",
            password: "from-json",
          },
        ]),
      ],
      "hosts.json",
      { type: "application/json" },
    );
    const input = wrapper.get("#host-import-file");
    Object.defineProperty(input.element, "files", { configurable: true, value: [file] });
    await input.trigger("change");
    await flushPromises();

    expect(wrapper.text()).toContain("将导入 1 台主机");
    const confirm = wrapper
      .findAll(".dialog button")
      .find((button) => button.text() === "导入");
    await confirm?.trigger("click");
    await flushPromises();

    expect(fixtures.created).toHaveLength(1);
    expect(fixtures.created[0]).toMatchObject({
      name: "imported",
      address: "203.0.113.10",
      username: "ops",
      secret: "from-json",
    });
    expect(wrapper.text()).toContain("imported");
  });

  it("skips a JSON host that already exists", async () => {
    setup([sampleHost()]);
    const wrapper = await mountView(testRouter());

    const file = new File(
      [JSON.stringify([{ name: "dup", host: "192.168.1.10", username: "root" }])],
      "hosts.json",
      { type: "application/json" },
    );
    const input = wrapper.get("#host-import-file");
    Object.defineProperty(input.element, "files", { configurable: true, value: [file] });
    await input.trigger("change");
    await flushPromises();

    expect(wrapper.text()).not.toContain("将导入");
  });

  it("exports hosts as Electerm-compatible JSON", async () => {
    setup([sampleHost({ group: "汇智" })]);
    const wrapper = await mountView(testRouter());

    const blobs: Blob[] = [];
    vi.stubGlobal("URL", {
      createObjectURL: (blob: Blob) => {
        blobs.push(blob);
        return "blob:test";
      },
      revokeObjectURL: vi.fn(),
    });
    const click = vi.spyOn(HTMLAnchorElement.prototype, "click").mockImplementation(() => undefined);

    const exportButton = wrapper.findAll("button").find((button) => button.text() === "导出");
    await exportButton?.trigger("click");
    await flushPromises();

    expect(blobs).toHaveLength(1);
    const text = await blobs[0]?.text();
    const document = JSON.parse(text ?? "{}") as {
      bookmarks: Array<{ host: string; user_name: string; group: string }>;
    };
    expect(document.bookmarks[0]).toMatchObject({
      host: "192.168.1.10",
      user_name: "root",
      group: "汇智",
    });

    click.mockRestore();
    vi.unstubAllGlobals();
  });
});
