import { flushPromises, mount } from "@vue/test-utils";
import { describe, expect, it, vi } from "vitest";

import type { Settings, UpdateSettingsParams } from "../api/generated";
import { useConnectionStore } from "../stores/connection";
import { useUiStore } from "../stores/ui";
import {
  installFakeHost,
  sampleCommand,
  sampleProject,
  sampleRun,
  sampleSettings,
  type FakeHost,
} from "../test/harness";
import SettingsView from "./SettingsView.vue";

interface Fixtures {
  host: FakeHost;
  saved: UpdateSettingsParams[];
  shutdowns: { force: boolean }[];
}

function setup(overrides: Partial<Settings> = {}): Fixtures {
  const saved: UpdateSettingsParams[] = [];
  const shutdowns: { force: boolean }[] = [];
  let current = sampleSettings(overrides);

  const host = installFakeHost({
    "events.subscribe": () => ({ subscriptionId: "subscription-1" }),
    "settings.get": () => ({ settings: current }),
    "settings.update": (params: UpdateSettingsParams) => {
      saved.push(params);
      current = params.settings;
      return { settings: current };
    },
    "system.info": () => ({
      info: {
        daemonVersion: "0.1.0",
        protocolVersion: 1,
        pid: 4242,
        startedAt: "2026-07-30T09:00:00Z",
        uptimeMs: 3_723_000,
        databasePath: "C:/data/project-console.db",
        logDirectory: "C:/data/logs",
      },
    }),
    "system.shutdown": (params: { force: boolean }) => {
      shutdowns.push(params);
      return { accepted: true };
    },
    "projects.list": () => ({ items: [sampleProject()], total: 1 }),
    "commands.list": () => ({
      items: [sampleCommand({ env: { API_TOKEN: "super-secret", RUST_LOG: "info" } })],
    }),
    "runs.list": () => ({ items: [sampleRun()] }),
  });

  return { host, saved, shutdowns };
}

async function mountView() {
  const connection = useConnectionStore();
  await connection.initialize();
  const wrapper = mount(SettingsView);
  await flushPromises();
  return wrapper;
}

describe("SettingsView", () => {
  it("shows the daemon health panel with version, pid, paths and uptime", async () => {
    setup();
    const wrapper = await mountView();

    expect(wrapper.text()).toContain("已连接");
    expect(wrapper.text()).toContain("0.1.0");
    expect(wrapper.text()).toContain("v1");
    expect(wrapper.text()).toContain("4242");
    expect(wrapper.text()).toContain("C:/data/project-console.db");
    expect(wrapper.text()).toContain("C:/data/logs");
    expect(wrapper.text()).toContain("1:02:03");
  });

  it("persists settings through the daemon and applies the theme locally", async () => {
    const fixtures = setup();
    const wrapper = await mountView();

    await wrapper.get("#setting-theme").setValue("dark");
    await wrapper.get("#setting-stop-timeout").setValue("15000");
    await wrapper.get("#setting-max-file").setValue("4");
    await wrapper.get("#setting-max-total").setValue("64");
    await wrapper.get("#setting-max-files").setValue("12");
    await wrapper.get("input[type='checkbox']").setValue(true);
    await wrapper.get("form").trigger("submit");
    await flushPromises();

    expect(fixtures.saved).toEqual([
      {
        settings: {
          theme: "dark",
          defaultStopTimeoutMs: 15_000,
          launchDaemonAtLogin: true,
          maxRunsPerCommand: 200,
          terminalBackgroundPath: null,
          terminalBackgroundOpacity: 22,
          logRetention: {
            maxFileBytes: 4 * 1_024 * 1_024,
            maxTotalBytes: 64 * 1_024 * 1_024,
            maxFilesPerCommand: 12,
          },
        },
      },
    ]);
    expect(document.documentElement.dataset["theme"]).toBe("dark");
  });

  it("registers the login entry when the preference is turned on", async () => {
    const fixtures = setup();
    const wrapper = await mountView();

    await wrapper.get("input[type='checkbox']").setValue(true);
    await wrapper.get("form").trigger("submit");
    await flushPromises();

    expect(fixtures.host.launchAtLoginWrites).toEqual([true]);
    expect(fixtures.host.launchAtLogin).toBe(true);

    // Turning it back off must remove the entry, not leave it behind.
    await wrapper.get("input[type='checkbox']").setValue(false);
    await wrapper.get("form").trigger("submit");
    await flushPromises();

    expect(fixtures.host.launchAtLoginWrites).toEqual([true, false]);
    expect(fixtures.host.launchAtLogin).toBe(false);
  });

  it("reports a failed login entry without failing the save", async () => {
    const fixtures = setup();
    const wrapper = await mountView();
    fixtures.host.launchAtLoginError = {
      message: "无法写入登录启动项：拒绝访问",
      unsupported: false,
    };

    await wrapper.get("input[type='checkbox']").setValue(true);
    await wrapper.get("form").trigger("submit");
    await flushPromises();

    // The preference is the daemon's to keep, so the save itself still counts.
    expect(fixtures.saved.at(-1)?.settings.launchDaemonAtLogin).toBe(true);
    const ui = useUiStore();
    expect(ui.toasts.some((toast) => toast.kind === "error")).toBe(true);
    expect(ui.toasts.some((toast) => toast.message === "登录自启动项未能写入")).toBe(true);
  });

  it("blocks invalid retention values before calling the daemon", async () => {
    const fixtures = setup();
    const wrapper = await mountView();

    await wrapper.get("#setting-max-file").setValue("64");
    await wrapper.get("#setting-max-total").setValue("8");
    await wrapper.get("#setting-stop-timeout").setValue("10");
    await wrapper.get("form").trigger("submit");
    await flushPromises();

    expect(wrapper.get("#setting-max-total-error").text()).toContain("总量上限需不小于单文件上限");
    expect(wrapper.get("#setting-stop-timeout-error").text()).toContain("需在 100 到 600000");
    expect(fixtures.saved).toHaveLength(0);
  });

  it("surfaces daemon validation errors on the matching field", async () => {
    const fixtures = setup();
    fixtures.host.setHandlers({
      "settings.update": () => {
        throw {
          code: -32022,
          message: "must be between 1 and 4096",
          data: { field: "logRetention.maxFilesPerCommand" },
        };
      },
    });
    const wrapper = await mountView();

    await wrapper.get("form").trigger("submit");
    await flushPromises();

    expect(wrapper.get("#setting-max-files-error").text()).toContain("must be between 1 and 4096");
  });

  it("exports diagnostics without credentials or environment values", async () => {
    setup();
    const wrapper = await mountView();

    const generate = wrapper
      .findAll("button")
      .find((button) => button.text() === "生成诊断信息");
    await generate?.trigger("click");
    await flushPromises();

    const report = (wrapper.get("textarea.report").element as HTMLTextAreaElement).value;
    expect(report).toContain("\"appVersion\": \"0.1.0-test\"");
    expect(report).toContain("API_TOKEN");
    expect(report).toContain("\"sensitive\": true");
    // Values are redacted; only variable names are exported.
    expect(report).not.toContain("super-secret");
    expect(report).not.toContain("token\":");
    expect(report).toContain("\"activeRuns\": 1");
    expect(wrapper.text()).toContain("不包含会话凭据");

    const writeText = vi.fn(() => Promise.resolve());
    Object.defineProperty(navigator, "clipboard", {
      configurable: true,
      value: { writeText },
    });
    const copy = wrapper.findAll("button").find((button) => button.text() === "复制");
    await copy?.trigger("click");
    await flushPromises();
    expect(writeText).toHaveBeenCalledWith(report);
  });

  it("requires confirmation before shutting the daemon down", async () => {
    const fixtures = setup();
    const wrapper = await mountView();

    const shutdown = wrapper
      .findAll("button")
      .find((button) => button.text() === "关闭守护进程");
    await shutdown?.trigger("click");
    await flushPromises();
    expect(wrapper.text()).toContain("所有受管进程会被有序停止");
    expect(fixtures.shutdowns).toHaveLength(0);

    const dialogButtons = wrapper.findAll("[role='dialog'] button");
    await dialogButtons.at(-1)?.trigger("click");
    await flushPromises();
    expect(fixtures.shutdowns).toEqual([{ force: false }]);
  });

  it("keeps controls disabled while the daemon is unreachable", async () => {
    const host = installFakeHost({});
    host.status = {
      state: "unavailable",
      attempt: 3,
      protocolVersion: null,
      daemonVersion: null,
      sessionId: null,
      daemonPid: null,
      incompatible: false,
      message: "daemon discovery failed",
    };

    const wrapper = await mountView();

    expect(wrapper.text()).toContain("不可用");
    // Settings cannot be read, so the form is replaced by a retryable notice.
    expect(wrapper.find("form").exists()).toBe(false);
    expect(wrapper.text()).toContain("重试");
    expect(wrapper.text()).toContain("守护进程不可用时无法读取诊断信息");
    const shutdown = wrapper
      .findAll("button")
      .find((button) => button.text() === "关闭守护进程");
    expect(shutdown?.attributes("disabled")).toBeDefined();
    const generate = wrapper
      .findAll("button")
      .find((button) => button.text() === "生成诊断信息");
    expect(generate?.attributes("disabled")).toBeDefined();
  });
});
