import { flushPromises, mount } from "@vue/test-utils";
import { describe, expect, it, vi } from "vitest";
import { createMemoryHistory, createRouter, type Router } from "vue-router";

import type {
  CreateSftpEntryParams,
  DeleteSftpEntryParams,
  SftpEntry,
  WriteSftpFileParams,
} from "../api/generated";
import {
  installFakeHost,
  sampleSftpEntry,
  sampleSftpSession,
  type FakeHost,
  type RpcHandlers,
} from "../test/harness";
import { bytesToBase64 } from "../utils/base64";
import { AUTO_SAVE_DELAY_MS, useSftpStore } from "../stores/sftp";
import { useUiStore } from "../stores/ui";
import FileManagerView from "./FileManagerView.vue";

const SESSION_ID = "sftp-session-1";

interface FileFixtures {
  host: FakeHost;
  /** Every `sftp.delete` the view performed, in order. */
  deletes: DeleteSftpEntryParams[];
}

function setup(entries: SftpEntry[], extra: RpcHandlers = {}): FileFixtures {
  const deletes: DeleteSftpEntryParams[] = [];

  const host = installFakeHost({
    "events.subscribe": () => ({ subscriptionId: "sub-1" }),
    "sftp.sessions": () => ({ items: [sampleSftpSession()] }),
    "hosts.list": () => ({ items: [] }),
    "shell.list": () => ({ items: [] }),
    "sftp.list": () => ({ path: "/root", entries }),
    "sftp.delete": (params: DeleteSftpEntryParams) => {
      deletes.push(params);
      return { accepted: true };
    },
    ...extra,
  });

  return { host, deletes };
}

function readResult(content: string): { contentBase64: string; size: number; modifiedAt: string } {
  return {
    contentBase64: bytesToBase64(new TextEncoder().encode(content)),
    size: content.length,
    modifiedAt: "2026-08-13T07:00:00Z",
  };
}

function testRouter(): Router {
  return createRouter({
    history: createMemoryHistory(),
    routes: [
      { path: "/files", name: "files", component: { template: "<div />" } },
      { path: "/hosts", name: "hosts", component: { template: "<div />" } },
    ],
  });
}

async function mountView() {
  const router = testRouter();
  await router.push({ name: "files" });
  await router.isReady();
  const wrapper = mount(FileManagerView, { global: { plugins: [router] } });
  await flushPromises();
  return wrapper;
}

type View = Awaited<ReturnType<typeof mountView>>;

async function openRowMenu(wrapper: View, index = 0): Promise<void> {
  const row = wrapper.findAll(".file-row").at(index);
  await row?.trigger("contextmenu", { clientX: 40, clientY: 60 });
  await flushPromises();
}

async function clickMenuItem(wrapper: View, label: string): Promise<void> {
  const item = wrapper.findAll("[role='menuitem']").find((entry) => entry.text() === label);
  await item?.trigger("click");
  await flushPromises();
}

function dialogText(wrapper: View): string {
  return wrapper.find("[role='dialog']").exists() ? wrapper.find("[role='dialog']").text() : "";
}

async function clickDialogButton(wrapper: View, label: string): Promise<void> {
  const button = wrapper
    .find("[role='dialog']")
    .findAll("button")
    .find((candidate) => candidate.text() === label);
  await button?.trigger("click");
  await flushPromises();
}

describe("FileManagerView", () => {
  it("lists the connected session's directory entries", async () => {
    setup([
      sampleSftpEntry({ name: "www", path: "/root/www", isDir: true }),
      sampleSftpEntry({ name: "app.log", path: "/root/app.log" }),
    ]);
    const wrapper = await mountView();

    const names = wrapper.findAll(".file-name").map((node) => node.text());
    expect(names).toEqual(["www", "app.log"]);
    expect(wrapper.text()).toContain("-rw-r--r--");
    expect(wrapper.text()).toContain("root:root");
  });

  it("deletes a file only after the confirmation was accepted", async () => {
    const fixtures = setup([sampleSftpEntry()]);
    const wrapper = await mountView();

    await openRowMenu(wrapper);
    await clickMenuItem(wrapper, "删除");

    // 菜单点了「删除」只是打开确认框，RPC 还不能发出去。
    expect(fixtures.deletes).toEqual([]);
    expect(dialogText(wrapper)).toContain("确定删除「app.log」吗？");

    await clickDialogButton(wrapper, "删除");

    expect(fixtures.deletes).toEqual([{ sessionId: SESSION_ID, path: "/root/app.log" }]);
  });

  it("spells out that deleting a directory is recursive", async () => {
    setup([sampleSftpEntry({ name: "www", path: "/root/www", isDir: true })]);
    const wrapper = await mountView();

    await openRowMenu(wrapper);
    await clickMenuItem(wrapper, "删除");

    expect(dialogText(wrapper)).toContain("将递归删除其中全部内容");
  });

  it("cancelling the confirmation leaves the entry alone", async () => {
    const fixtures = setup([sampleSftpEntry()]);
    const wrapper = await mountView();

    await openRowMenu(wrapper);
    await clickMenuItem(wrapper, "删除");
    await clickDialogButton(wrapper, "取消");

    expect(fixtures.deletes).toEqual([]);
    expect(wrapper.findAll(".file-row")).toHaveLength(1);
  });

  it("hides open-with and editor choices on directories", async () => {
    setup([sampleSftpEntry({ name: "www", path: "/root/www", isDir: true })]);
    const wrapper = await mountView();

    await openRowMenu(wrapper);
    const items = wrapper.findAll("[role='menuitem']").map((item) => item.text());
    expect(items).toContain("打开");
    expect(items).toContain("删除");
    expect(items).toContain("快速删除(rm命令)");
    expect(items).toContain("文件权限...");
    expect(items).toContain("打包下载");
    expect(items).not.toContain("打开方式");
    expect(items).not.toContain("选择文本编辑器");
    expect(items).not.toContain("下载");
  });

  it("offers open-with and local editors only for files", async () => {
    setup([sampleSftpEntry()]);
    const wrapper = await mountView();

    await openRowMenu(wrapper);
    const items = wrapper.findAll("[role='menuitem']").map((item) => item.text());
    expect(items).toContain("打开");
    expect(items).toContain("打开方式");
    expect(items).toContain("选择文本编辑器");
    expect(items).toContain("下载");
    expect(items).toContain("文件权限...");
  });

  it("creates a file from the new-file prompt", async () => {
    const creates: CreateSftpEntryParams[] = [];
    setup([sampleSftpEntry()], {
      "sftp.create": (params: CreateSftpEntryParams) => {
        creates.push(params);
        return { accepted: true };
      },
    });
    const wrapper = await mountView();

    await openRowMenu(wrapper);
    await clickMenuItem(wrapper, "文件");
    await flushPromises();

    const input = wrapper.find("[role='dialog'] input");
    expect(input.exists()).toBe(true);
    await input.setValue("notes.txt");
    await clickDialogButton(wrapper, "确定");
    await flushPromises();

    expect(creates).toEqual([
      { sessionId: SESSION_ID, directory: "/root", name: "notes.txt", isDir: false },
    ]);
  });

  it("opens nginx.conf in the visual editor on double-click", async () => {
    const conf = ["server {", "    listen 80;", "    server_name example.com;", "}", ""].join("\n");
    setup([sampleSftpEntry({ name: "nginx.conf", path: "/etc/nginx/nginx.conf", size: conf.length })], {
      "sftp.read": () => readResult(conf),
    });
    const wrapper = await mountView();

    await wrapper.get(".file-row").trigger("dblclick");
    await flushPromises();

    expect(wrapper.get(".editor-name").text()).toBe("nginx.conf");
    expect(wrapper.text()).toContain("可视化");
    expect(wrapper.text()).toContain("server example.com");
    expect(wrapper.find(".nginx-form").exists()).toBe(true);

    const sourceTab = wrapper.findAll("[role='tab']").find((tab) => tab.text() === "源码");
    await sourceTab?.trigger("click");
    await flushPromises();
    expect(wrapper.find(".code-host").exists()).toBe(true);
    expect(wrapper.find(".cm-editor").exists()).toBe(true);
    wrapper.unmount();
  });

  it("saves a visual nginx edit through auto-save", async () => {
    vi.useFakeTimers();
    const writes: WriteSftpFileParams[] = [];
    const conf = "server { listen 80; }\n";
    setup([sampleSftpEntry({ name: "nginx.conf", path: "/etc/nginx/nginx.conf" })], {
      "sftp.read": () => readResult(conf),
      "sftp.write": (params: WriteSftpFileParams) => {
        writes.push(params);
        return { accepted: true };
      },
    });
    const wrapper = await mountView();
    await wrapper.get(".file-row").trigger("dblclick");
    await flushPromises();

    const args = wrapper.findAll("input").find((input) => {
      return (input.element as HTMLInputElement).value === "80";
    });
    await args?.setValue("443 ssl");
    await args?.trigger("change");
    await vi.advanceTimersByTimeAsync(AUTO_SAVE_DELAY_MS);
    await flushPromises();

    expect(writes).toHaveLength(1);
    expect(atob(writes[0]?.contentBase64 ?? "")).toContain("listen 443 ssl;");
    vi.useRealTimers();
  });

  it("opens a plain log in the source editor without a visual tab", async () => {
    setup([sampleSftpEntry()], {
      "sftp.read": () => readResult("hello\n"),
    });
    const wrapper = await mountView();
    await wrapper.get(".file-row").trigger("dblclick");
    await flushPromises();

    expect(wrapper.get(".editor-name").text()).toBe("app.log");
    expect(wrapper.find("[role='tablist']").exists()).toBe(false);
    expect(wrapper.find(".code-host").exists()).toBe(true);
    wrapper.unmount();
  });

  it("saves source edits to a shell script", async () => {
    vi.useFakeTimers();
    const writes: WriteSftpFileParams[] = [];
    setup([sampleSftpEntry({ name: "run.sh", path: "/root/run.sh" })], {
      "sftp.read": () => readResult("#!/bin/sh\necho hi\n"),
      "sftp.write": (params: WriteSftpFileParams) => {
        writes.push(params);
        return { accepted: true };
      },
    });
    const wrapper = await mountView();
    await wrapper.get(".file-row").trigger("dblclick");
    await flushPromises();

    expect(wrapper.get(".editor-name").text()).toBe("run.sh");
    expect(wrapper.find(".cm-editor").exists()).toBe(true);
    useSftpStore().updateEditorContent("#!/bin/sh\necho hello\n");
    await vi.advanceTimersByTimeAsync(AUTO_SAVE_DELAY_MS);
    await flushPromises();

    expect(writes).toHaveLength(1);
    expect(atob(writes[0]?.contentBase64 ?? "")).toContain("echo hello");
    vi.useRealTimers();
    wrapper.unmount();
  });

  it("opens and saves a json file from the visual tree", async () => {
    vi.useFakeTimers();
    const writes: WriteSftpFileParams[] = [];
    setup([sampleSftpEntry({ name: "app.json", path: "/root/app.json" })], {
      "sftp.read": () => readResult('{"port":80}'),
      "sftp.write": (params: WriteSftpFileParams) => {
        writes.push(params);
        return { accepted: true };
      },
    });
    const wrapper = await mountView();
    await wrapper.get(".file-row").trigger("dblclick");
    await flushPromises();

    expect(wrapper.get(".editor-name").text()).toBe("app.json");
    expect(wrapper.find(".json-tree").exists()).toBe(true);
    const port = wrapper.findAll("input").find((input) => {
      return (input.element as HTMLInputElement).value === "80";
    });
    await port?.setValue("443");
    await port?.trigger("change");
    await vi.advanceTimersByTimeAsync(AUTO_SAVE_DELAY_MS);
    await flushPromises();

    expect(writes).toHaveLength(1);
    expect(JSON.parse(atob(writes[0]?.contentBase64 ?? ""))).toEqual({ port: 443 });
    vi.useRealTimers();
    wrapper.unmount();
  });

  it("opens and saves an env file from the key-value form", async () => {
    vi.useFakeTimers();
    const writes: WriteSftpFileParams[] = [];
    setup([sampleSftpEntry({ name: ".env", path: "/root/.env" })], {
      "sftp.read": () => readResult("PORT=80\n"),
      "sftp.write": (params: WriteSftpFileParams) => {
        writes.push(params);
        return { accepted: true };
      },
    });
    const wrapper = await mountView();
    await wrapper.get(".file-row").trigger("dblclick");
    await flushPromises();

    expect(wrapper.find(".ini-body").exists()).toBe(true);
    const port = wrapper.findAll("input").find((input) => {
      return (input.element as HTMLInputElement).value === "80";
    });
    await port?.setValue("443");
    await port?.trigger("change");
    await vi.advanceTimersByTimeAsync(AUTO_SAVE_DELAY_MS);
    await flushPromises();

    expect(writes).toHaveLength(1);
    expect(atob(writes[0]?.contentBase64 ?? "")).toContain("PORT=443");
    vi.useRealTimers();
    wrapper.unmount();
  });

  it("beautifies json from the format button", async () => {
    setup([sampleSftpEntry({ name: "app.json", path: "/root/app.json" })], {
      "sftp.read": () => readResult('{"a":1,"b":[2,3]}'),
    });
    const wrapper = await mountView();
    await wrapper.get(".file-row").trigger("dblclick");
    await flushPromises();

    const format = wrapper.findAll("button").find((button) => button.text() === "格式化");
    expect(format).toBeDefined();
    await format?.trigger("click");

    expect(useSftpStore().editor?.content).toBe(
      ['{', '  "a": 1,', '  "b": [', "    2,", "    3", "  ]", "}", ""].join("\n"),
    );
    wrapper.unmount();
  });

  it("does not offer format for a plain log", async () => {
    setup([sampleSftpEntry()], {
      "sftp.read": () => readResult("hello\n"),
    });
    const wrapper = await mountView();
    await wrapper.get(".file-row").trigger("dblclick");
    await flushPromises();

    const format = wrapper.findAll("button").find((button) => button.text() === "格式化");
    expect(format).toBeUndefined();
    wrapper.unmount();
  });

  it("toasts when json cannot be formatted", async () => {
    setup([sampleSftpEntry({ name: "broken.json", path: "/root/broken.json" })], {
      "sftp.read": () => readResult("{"),
    });
    const wrapper = await mountView();
    await wrapper.get(".file-row").trigger("dblclick");
    await flushPromises();

    const format = wrapper.findAll("button").find((button) => button.text() === "格式化");
    await format?.trigger("click");
    expect(useUiStore().toasts[0]?.message).toContain("格式化失败");
    wrapper.unmount();
  });
});
