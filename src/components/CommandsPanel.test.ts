import { flushPromises, mount } from "@vue/test-utils";
import { describe, expect, it } from "vitest";

import type {
  Command,
  CreateCommandParams,
  DetectedCommand,
  ReorderCommandsParams,
  StopRunParams,
} from "../api/generated";
import { useConnectionStore } from "../stores/connection";
import { useRunsStore } from "../stores/runs";
import {
  installFakeHost,
  sampleCommand,
  sampleProject,
  sampleRun,
  type FakeHost,
} from "../test/harness";
import { openedUrls, resetOpenedUrls } from "../test/tauri-opener";
import CommandsPanel from "./CommandsPanel.vue";

interface Fixtures {
  host: FakeHost;
  created: CreateCommandParams[];
  reordered: ReorderCommandsParams[];
  stopped: StopRunParams[];
  started: string[];
  restarted: string[];
  deleted: string[];
}

function setup(commands: Command[], detected: DetectedCommand[] = []): Fixtures {
  const created: CreateCommandParams[] = [];
  const reordered: ReorderCommandsParams[] = [];
  const stopped: StopRunParams[] = [];
  const started: string[] = [];
  const restarted: string[] = [];
  const deleted: string[] = [];

  const host = installFakeHost({
    "commands.list": () => ({ items: commands }),
    "commands.create": (params: CreateCommandParams) => {
      created.push(params);
      return { command: sampleCommand({ id: "command-new", ...params }) };
    },
    "commands.detect": () => ({ items: detected }),
    "commands.reorder": (params: ReorderCommandsParams) => {
      reordered.push(params);
      return { accepted: true };
    },
    "commands.delete": (params: { commandId: string }) => {
      deleted.push(params.commandId);
      return { deleted: true };
    },
    "runs.start": (params: { commandId: string }) => {
      started.push(params.commandId);
      return { run: sampleRun({ commandId: params.commandId, state: "running" }) };
    },
    "runs.restart": (params: { commandId: string }) => {
      restarted.push(params.commandId);
      return { run: sampleRun({ commandId: params.commandId, restartAttempt: 1 }) };
    },
    "runs.stop": (params: StopRunParams) => {
      stopped.push(params);
      return { run: sampleRun({ state: "exited", exitCode: 0, endedAt: "2026-07-30T10:05:00Z" }) };
    },
    "settings.get": () => ({
      settings: {
        theme: "system",
        logRetention: {
          maxFileBytes: 1_048_576,
          maxTotalBytes: 10_485_760,
          maxFilesPerCommand: 8,
        },
        maxRunsPerCommand: 200,
        defaultStopTimeoutMs: 7_500,
        launchDaemonAtLogin: false,
      },
    }),
  });

  return { host, created, reordered, stopped, started, restarted, deleted };
}

async function mountPanel(archived = false, focusCommandId: string | null = null) {
  const connection = useConnectionStore();
  await connection.initialize();
  const wrapper = mount(CommandsPanel, {
    props: { project: sampleProject({ archived }), focusCommandId },
  });
  await flushPromises();
  return wrapper;
}

function buttonByText(wrapper: ReturnType<typeof mount>, text: string) {
  return wrapper.findAll("button").find((button) => button.text() === text);
}

describe("CommandsPanel", () => {
  it("persists structured args, env, cwd and lifecycle fields", async () => {
    const fixtures = setup([]);
    const wrapper = await mountPanel();

    await buttonByText(wrapper, "新增命令")?.trigger("click");
    await flushPromises();

    // The stop timeout defaults to the daemon-owned setting.
    expect((wrapper.get("#command-timeout").element as HTMLInputElement).value).toBe("7500");

    await wrapper.get("#command-name").setValue("接口服务");
    await wrapper.get("#command-program").setValue("cargo");
    await buttonByText(wrapper, "添加参数")?.trigger("click");
    await wrapper.get("input[aria-label='参数 1']").setValue("run");
    await buttonByText(wrapper, "添加参数")?.trigger("click");
    await wrapper.get("input[aria-label='参数 2']").setValue("--release");
    await wrapper.get("#command-cwd").setValue("services/api");
    await buttonByText(wrapper, "添加变量")?.trigger("click");
    await wrapper.get("input[aria-label='环境变量名 1']").setValue("RUST_LOG");
    await wrapper.get("input[aria-label='环境变量值 1']").setValue("info");
    await wrapper.get("#command-mode").setValue("direct");
    await wrapper.get("#command-restart").setValue("on-failure");
    await wrapper.get("#command-timeout").setValue("12000");
    await wrapper.get("input[type='checkbox']").setValue(true);
    await wrapper.get("form").trigger("submit");
    await flushPromises();

    expect(fixtures.created).toEqual([
      {
        projectId: "project-1",
        name: "接口服务",
        program: "cargo",
        args: ["run", "--release"],
        cwd: "services/api",
        env: { RUST_LOG: "info" },
        executionMode: "direct",
        autostart: true,
        restartPolicy: "on-failure",
        stopTimeoutMs: 12_000,
      },
    ]);
  });

  it("splits a whole command line into the program and argument array", async () => {
    const fixtures = setup([]);
    const wrapper = await mountPanel();

    await buttonByText(wrapper, "新增命令")?.trigger("click");
    await flushPromises();

    // The line as someone would have typed it in a terminal, quotes and all.
    await wrapper.get("#command-name").setValue("接口服务");
    await wrapper.get("#command-line").setValue('node "my script.js" --port 3000');
    await flushPromises();

    // The split is shown before saving, so a wrong guess is visible.
    expect((wrapper.get("#command-program").element as HTMLInputElement).value).toBe("node");
    expect(wrapper.get(".preview").text()).toContain("my script.js");

    await wrapper.get("form").trigger("submit");
    await flushPromises();

    expect(fixtures.created[0]?.program).toBe("node");
    expect(fixtures.created[0]?.args).toEqual(["my script.js", "--port", "3000"]);
  });

  it("keeps a shell command line as one script so && is not split into args", async () => {
    const fixtures = setup([]);
    const wrapper = await mountPanel();

    await buttonByText(wrapper, "新增命令")?.trigger("click");
    await flushPromises();

    await wrapper.get("#command-name").setValue("运行sit环境");
    await wrapper.get("#command-mode").setValue("shell");
    await wrapper.get("#command-mode").trigger("change");
    await wrapper.get("#command-line").setValue("npm install && npm run dev:sit");
    await flushPromises();

    expect(wrapper.get(".preview").text()).toBe("npm install && npm run dev:sit");

    await wrapper.get("form").trigger("submit");
    await flushPromises();

    expect(fixtures.created[0]?.executionMode).toBe("shell");
    expect(fixtures.created[0]?.program).toBe("npm install && npm run dev:sit");
    expect(fixtures.created[0]?.args).toEqual([]);
  });

  it("collapses an already-split line when switching to shell mode", async () => {
    const fixtures = setup([]);
    const wrapper = await mountPanel();

    await buttonByText(wrapper, "新增命令")?.trigger("click");
    await flushPromises();

    await wrapper.get("#command-name").setValue("运行sit环境");
    await wrapper.get("#command-line").setValue("npm install && npm run dev:sit");
    await flushPromises();

    expect(wrapper.get(".preview").text()).toContain("&&");
    expect(wrapper.text()).toContain("请改成「通过");

    await wrapper.get("#command-mode").setValue("shell");
    await wrapper.get("#command-mode").trigger("change");
    await flushPromises();

    expect(wrapper.get(".preview").text()).toBe("npm install && npm run dev:sit");

    await wrapper.get("form").trigger("submit");
    await flushPromises();

    expect(fixtures.created[0]?.program).toBe("npm install && npm run dev:sit");
    expect(fixtures.created[0]?.args).toEqual([]);
  });

  it("offers the commands the project declares and fills the form from one", async () => {
    const fixtures = setup(
      [],
      [
        {
          name: "dev",
          program: "pnpm",
          args: ["run", "dev"],
          source: "package-json",
          detail: "vite --port 5173",
        },
      ],
    );
    const wrapper = await mountPanel();

    await buttonByText(wrapper, "新增命令")?.trigger("click");
    await flushPromises();

    const suggestion = wrapper.findAll("button.chip").find((chip) => chip.text().includes("dev"));
    expect(suggestion?.text()).toContain("package.json");

    await suggestion?.trigger("click");
    await flushPromises();

    expect((wrapper.get("#command-name").element as HTMLInputElement).value).toBe("dev");
    expect((wrapper.get("#command-line").element as HTMLInputElement).value).toBe("pnpm run dev");

    await wrapper.get("form").trigger("submit");
    await flushPromises();

    expect(fixtures.created[0]?.program).toBe("pnpm");
    expect(fixtures.created[0]?.args).toEqual(["run", "dev"]);
  });

  it("rejects invalid names and timeouts before calling the daemon", async () => {
    const fixtures = setup([]);
    const wrapper = await mountPanel();

    await buttonByText(wrapper, "新增命令")?.trigger("click");
    await flushPromises();
    await wrapper.get("#command-timeout").setValue("0");
    await wrapper.get("form").trigger("submit");
    await flushPromises();

    expect(wrapper.text()).toContain("请填写命令名称");
    expect(wrapper.text()).toContain("请填写要执行的命令");
    expect(wrapper.get("#command-timeout-error").text()).toContain("停止超时需在 100 到 300000");
    expect(fixtures.created).toHaveLength(0);
  });

  it("keeps the stop timeout spinner on round values", async () => {
    setup([]);
    const wrapper = await mountPanel();

    await buttonByText(wrapper, "新增命令")?.trigger("click");
    await flushPromises();

    // A number input takes its step base from `min`, so a minimum that is not a
    // multiple of the step puts round values off the grid and makes one spinner
    // click turn 10000 into 10001.
    const input = wrapper.get("#command-timeout").element as HTMLInputElement;
    expect(Number(input.min) % Number(input.step)).toBe(0);

    input.value = "10000";
    input.stepUp();
    expect(input.value).toBe("10100");
  });

  it("masks credential-like environment values and never prints them in the row", async () => {
    setup([sampleCommand({ env: { API_TOKEN: "super-secret", RUST_LOG: "debug" } })]);
    const wrapper = await mountPanel();

    expect(wrapper.text()).toContain("API_TOKEN=••••");
    expect(wrapper.text()).toContain("RUST_LOG");
    expect(wrapper.text()).not.toContain("super-secret");

    await buttonByText(wrapper, "编辑")?.trigger("click");
    await flushPromises();

    const values = wrapper.findAll("input[aria-label^='环境变量值']");
    const secret = values.find(
      (input) => (input.element as HTMLInputElement).value === "super-secret",
    );
    expect(secret?.attributes("type")).toBe("password");

    const reveal = wrapper
      .findAll("button")
      .find((button) => button.attributes("aria-label") === "显示 API_TOKEN 的值");
    await reveal?.trigger("click");
    const revealedValues = wrapper.findAll("input[aria-label^='环境变量值']");
    const revealed = revealedValues.find(
      (input) => (input.element as HTMLInputElement).value === "super-secret",
    );
    expect(revealed?.attributes("type")).toBe("text");
  });

  it("drives start, stop and restart with conflict-aware disabled states", async () => {
    const fixtures = setup([sampleCommand()]);
    const wrapper = await mountPanel();

    expect(buttonByText(wrapper, "启动")?.attributes("disabled")).toBeUndefined();
    expect(buttonByText(wrapper, "停止")?.attributes("disabled")).toBeDefined();

    await buttonByText(wrapper, "启动")?.trigger("click");
    await flushPromises();
    expect(fixtures.started).toEqual(["command-1"]);
    expect(wrapper.text()).toContain("运行中");
    expect(wrapper.text()).toContain("PID 1234");

    // A live run blocks a second start and blocks deletion.
    expect(buttonByText(wrapper, "启动")?.attributes("disabled")).toBeDefined();
    expect(buttonByText(wrapper, "删除")?.attributes("disabled")).toBeDefined();

    await buttonByText(wrapper, "停止")?.trigger("click");
    await flushPromises();
    expect(wrapper.text()).toContain("停止运行实例");
    expect(fixtures.stopped).toHaveLength(0);

    const dialogButtons = wrapper.findAll("[role='dialog'] button");
    await dialogButtons.at(-1)?.trigger("click");
    await flushPromises();
    expect(fixtures.stopped).toEqual([{ runId: "run-1", force: false }]);
    expect(wrapper.text()).toContain("已完成");

    await buttonByText(wrapper, "重启")?.trigger("click");
    await flushPromises();
    expect(fixtures.restarted).toEqual(["command-1"]);
    expect(wrapper.text()).toContain("已重启 1 次");
  });

  it("says which request a control is waiting on", async () => {
    const fixtures = setup([sampleCommand()]);
    // Managed processes no longer open a console window, so the button itself
    // has to show that the click landed.
    const inFlight: { finish: () => void } = { finish: () => {} };
    fixtures.host.setHandlers({
      "runs.start": () =>
        new Promise((resolve) => {
          inFlight.finish = () => resolve({ run: sampleRun({ state: "running" }) });
        }),
    });
    const wrapper = await mountPanel();

    await buttonByText(wrapper, "启动")?.trigger("click");
    await flushPromises();
    expect(buttonByText(wrapper, "启动中")).toBeDefined();
    expect(wrapper.find(".button-spinner").exists()).toBe(true);

    inFlight.finish();
    await flushPromises();
    expect(buttonByText(wrapper, "启动中")).toBeUndefined();
    expect(wrapper.find(".button-spinner").exists()).toBe(false);
  });

  it("offers the log shortcut only while a run is active", async () => {
    setup([sampleCommand()]);
    const wrapper = await mountPanel();

    expect(buttonByText(wrapper, "查看日志")).toBeUndefined();

    await buttonByText(wrapper, "启动")?.trigger("click");
    await flushPromises();

    await buttonByText(wrapper, "查看日志")?.trigger("click");
    expect(wrapper.emitted("inspect")?.[0]?.[0]).toMatchObject({ id: "command-1" });

    await buttonByText(wrapper, "停止")?.trigger("click");
    await flushPromises();
    await wrapper.findAll("[role='dialog'] button").at(-1)?.trigger("click");
    await flushPromises();

    expect(buttonByText(wrapper, "查看日志")).toBeUndefined();
  });

  it("turns the outcome badge into the way into a finished run's log", async () => {
    const fixtures = setup([sampleCommand()]);
    fixtures.host.setHandlers({
      "runs.list": () => ({
        items: [
          sampleRun({
            state: "failed",
            exitCode: 1,
            pid: null,
            endedAt: "2026-07-30T10:04:00Z",
          }),
        ],
      }),
    });
    const wrapper = await mountPanel();

    // The shortcut button belongs to a live run, so a failure would otherwise
    // leave nothing on the row that admits it has a log.
    expect(buttonByText(wrapper, "查看日志")).toBeUndefined();

    const badge = wrapper.get("button.badge--link");
    expect(badge.text()).toBe("失败 · 1");

    await badge.trigger("click");
    expect(wrapper.emitted("inspect")?.[0]?.[0]).toMatchObject({ id: "command-1" });
  });

  it("marks the command a log view came back to", async () => {
    setup([sampleCommand(), sampleCommand({ id: "command-2", name: "测试", sortOrder: 1 })]);
    const wrapper = await mountPanel(false, "command-2");

    const rows = wrapper.findAll("li.item");
    expect(rows[0]?.classes()).not.toContain("item--marked");
    expect(rows[1]?.classes()).toContain("item--marked");
  });

  it("marks nothing when no command was named", async () => {
    setup([sampleCommand()]);
    const wrapper = await mountPanel();

    expect(wrapper.find(".item--marked").exists()).toBe(false);
  });

  it("reorders commands through the daemon and rolls back on failure", async () => {
    const fixtures = setup([
      sampleCommand(),
      sampleCommand({ id: "command-2", name: "测试", sortOrder: 1 }),
    ]);
    const wrapper = await mountPanel();

    const moveDown = wrapper
      .findAll("button")
      .find((button) => button.attributes("aria-label") === "下移 开发服务");
    await moveDown?.trigger("click");
    await flushPromises();

    expect(fixtures.reordered).toEqual([
      { projectId: "project-1", commandIds: ["command-2", "command-1"] },
    ]);
    expect(wrapper.findAll("li .item-name").map((node) => node.text())).toEqual([
      "测试",
      "开发服务",
    ]);

    fixtures.host.setHandlers({
      "commands.reorder": () => {
        throw { code: -32022, message: "unknown command id" };
      },
    });
    const moveUp = wrapper
      .findAll("button")
      .find((button) => button.attributes("aria-label") === "上移 开发服务");
    await moveUp?.trigger("click");
    await flushPromises();

    // The optimistic order is restored when the daemon rejects it.
    expect(wrapper.findAll("li .item-name").map((node) => node.text())).toEqual([
      "测试",
      "开发服务",
    ]);
  });

  it("surfaces the address a running service announces and stops offering it once it exits", async () => {
    resetOpenedUrls();
    const fixtures = setup([sampleCommand()]);
    fixtures.host.setHandlers({
      "logs.tail": () => ({
        entries: [
          {
            runId: "run-1",
            seq: 1,
            occurredAt: "2026-07-30T10:00:01Z",
            stream: "stdout" as const,
            text: "  ➜  Local:   http://127.0.0.1:1420/",
          },
        ],
        firstSeq: 1,
        lastSeq: 1,
        gap: null,
      }),
    });
    const wrapper = await mountPanel();

    expect(wrapper.text()).not.toContain("访问地址");

    await buttonByText(wrapper, "启动")?.trigger("click");
    await flushPromises();
    await flushPromises();

    // The banner sits at the head of the log, so the read must start there and
    // not at the newest lines that `logs.tail` returns by default.
    expect(fixtures.host.calls.filter((call) => call.method === "logs.tail")).toContainEqual({
      method: "logs.tail",
      params: { runId: "run-1", afterSeq: 0, limit: 400 },
    });

    expect(wrapper.text()).toContain("访问地址");
    const link = wrapper
      .findAll("button.link")
      .find((button) => button.text() === "http://127.0.0.1:1420/");
    expect(link).toBeDefined();

    await link?.trigger("click");
    await flushPromises();
    expect(openedUrls()).toEqual(["http://127.0.0.1:1420/"]);

    // The address belongs to the run, so it must not outlive it.
    await buttonByText(wrapper, "停止")?.trigger("click");
    await flushPromises();
    await wrapper.findAll("[role='dialog'] button").at(-1)?.trigger("click");
    await flushPromises();
    await flushPromises();

    expect(wrapper.text()).not.toContain("访问地址");
  });

  it("starts every idle command in the arranged order", async () => {
    const fixtures = setup([
      sampleCommand({ id: "command-1", name: "接口", sortOrder: 0 }),
      sampleCommand({ id: "command-2", name: "前端", sortOrder: 1 }),
    ]);
    const wrapper = await mountPanel();

    await buttonByText(wrapper, "全部启动")?.trigger("click");
    await flushPromises();

    expect(fixtures.started).toEqual(["command-1", "command-2"]);
  });

  it("keeps sweeping after one command fails to start", async () => {
    const fixtures = setup([
      sampleCommand({ id: "command-1", name: "接口", sortOrder: 0 }),
      sampleCommand({ id: "command-2", name: "前端", sortOrder: 1 }),
    ]);
    fixtures.host.setHandlers({
      "runs.start": (params: { commandId: string }) => {
        if (params.commandId === "command-1") {
          throw { code: -32000, message: "spawn failed" };
        }
        fixtures.started.push(params.commandId);
        return { run: sampleRun({ commandId: params.commandId, state: "running" }) };
      },
    });
    const wrapper = await mountPanel();

    await buttonByText(wrapper, "全部启动")?.trigger("click");
    await flushPromises();

    expect(fixtures.started).toEqual(["command-2"]);
    expect(wrapper.text()).not.toContain("启动中…");
  });

  it("hides the batch controls when there is only one command", async () => {
    setup([sampleCommand()]);
    const wrapper = await mountPanel();

    expect(buttonByText(wrapper, "全部启动")).toBeUndefined();
    expect(buttonByText(wrapper, "全部停止")).toBeUndefined();
  });

  it("disables mutations while archived or disconnected", async () => {
    setup([sampleCommand()]);
    const runs = useRunsStore();
    const wrapper = await mountPanel(true);

    expect(buttonByText(wrapper, "新增命令")?.attributes("disabled")).toBeDefined();
    expect(buttonByText(wrapper, "启动")?.attributes("disabled")).toBeDefined();
    expect(runs.isPending("command-1")).toBe(false);
  });
});
