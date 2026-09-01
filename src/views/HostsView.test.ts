import { flushPromises, mount } from "@vue/test-utils";
import { describe, expect, it, vi } from "vitest";
import { createMemoryHistory, createRouter, type Router } from "vue-router";

import type {
  CreateHostParams,
  Host,
  ListHostsParams,
  OpenSshSessionParams,
} from "../api/generated";
import { installFakeHost, sampleHost, sampleSshSession, type FakeHost } from "../test/harness";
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
    global: { plugins: [router] },
  });
  await flushPromises();
  return wrapper;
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
    });
    expect(wrapper.text()).toContain("新服务器");
  });

  it("opens a session and navigates to the terminal view", async () => {
    const fixtures = setup([sampleHost()]);
    const router = testRouter();
    const wrapper = await mountView(router);

    const connectButton = wrapper
      .findAll("button")
      .find((button) => button.text() === "连接");
    await connectButton?.trigger("click");
    await flushPromises();

    expect(fixtures.opened).toHaveLength(1);
    expect(fixtures.opened[0]?.hostId).toBe("host-1");
    expect(router.currentRoute.value.name).toBe("ssh");
  });

  it("deletes a host after confirmation", async () => {
    const fixtures = setup([sampleHost()]);
    const wrapper = await mountView(testRouter());

    const deleteButton = wrapper
      .findAll("button")
      .find((button) => button.text() === "删除");
    await deleteButton?.trigger("click");
    await flushPromises();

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
