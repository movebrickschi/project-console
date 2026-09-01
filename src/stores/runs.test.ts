import { flushPromises } from "@vue/test-utils";
import { describe, expect, it } from "vitest";

import type { EventNotification, Run } from "../api/generated";
import {
  installFakeHost,
  sampleCommand,
  sampleRun,
  type FakeHost,
} from "../test/harness";
import { sentNotifications } from "../test/tauri-notification";
import { useCommandsStore } from "./commands";
import { useConnectionStore } from "./connection";
import { useRunsStore } from "./runs";
import { useUiStore } from "./ui";

function runChanged(run: Run): EventNotification {
  return {
    subscriptionId: "subscription-1",
    topic: "runs",
    occurredAt: "2026-07-30T10:00:01Z",
    type: "run.status_changed",
    payload: { run },
  };
}

async function setup(startState: Run["state"] = "starting"): Promise<{
  host: FakeHost;
  runs: ReturnType<typeof useRunsStore>;
  ui: ReturnType<typeof useUiStore>;
}> {
  const host = installFakeHost({
    "events.subscribe": () => ({ subscriptionId: "subscription-1" }),
    "commands.list": () => ({
      items: [
        sampleCommand({ id: "command-1", name: "开发服务" }),
        sampleCommand({ id: "command-2", name: "接口服务", sortOrder: 1 }),
      ],
    }),
    "runs.list": () => ({ items: [] }),
    "runs.start": (params: { commandId: string }) => ({
      run: sampleRun({
        id: `run-${params.commandId}`,
        commandId: params.commandId,
        state: startState,
        pid: startState === "running" ? 1234 : null,
      }),
    }),
  });
  await useConnectionStore().initialize();
  await useCommandsStore().load("project-1");
  return { host, runs: useRunsStore(), ui: useUiStore() };
}

function finished(
  commandId: string,
  exitCode: number,
  extras: Partial<Run> = {},
): Run {
  return sampleRun({
    id: `run-${commandId}`,
    commandId,
    state: exitCode === 0 ? "exited" : "failed",
    exitCode,
    endedAt: "2026-07-30T10:00:02Z",
    pid: null,
    terminationReason: `process exited with code ${exitCode}`,
    ...extras,
  });
}

describe("run completion notifications", () => {
  it("does not toast when a command merely starts running", async () => {
    const { host, runs, ui } = await setup("starting");

    await runs.start("command-1");
    await flushPromises();
    expect(sentNotifications()).toEqual([]);
    expect(ui.toasts.map((toast) => toast.message)).toContain("已启动");

    host.emitEvent(
      runChanged(
        sampleRun({
          id: "run-command-1",
          commandId: "command-1",
          state: "running",
        }),
      ),
    );
    await flushPromises();

    expect(ui.toasts.map((toast) => toast.message)).not.toContain("「开发服务」已完成");
    expect(sentNotifications()).toEqual([]);
  });

  it("announces after a command exits successfully", async () => {
    const { host, runs, ui } = await setup("starting");

    await runs.start("command-1");
    host.emitEvent(runChanged(sampleRun({ id: "run-command-1", commandId: "command-1", state: "running" })));
    host.emitEvent(runChanged(finished("command-1", 0)));
    await flushPromises();

    expect(ui.toasts.map((toast) => toast.message)).toContain("「开发服务」已完成");
    expect(sentNotifications()).toEqual([
      { title: "项目控制台", body: "「开发服务」已完成" },
    ]);
  });

  it("announces a failure when the process exits non-zero", async () => {
    const { host, runs } = await setup("starting");

    await runs.start("command-1");
    host.emitEvent(runChanged(finished("command-1", 1)));
    await flushPromises();

    expect(sentNotifications()).toEqual([
      { title: "项目控制台", body: "「开发服务」执行失败 · 退出码 1" },
    ]);
  });

  it("does not notify when history is loaded, only on a live transition", async () => {
    const host = installFakeHost({
      "events.subscribe": () => ({ subscriptionId: "subscription-1" }),
      "runs.list": () => ({
        items: [finished("command-1", 0)],
      }),
    });
    await useConnectionStore().initialize();
    const runs = useRunsStore();
    await runs.loadForProject("project-1");
    await flushPromises();

    expect(sentNotifications()).toEqual([]);

    host.emitEvent(runChanged(finished("command-1", 0)));
    await flushPromises();
    expect(sentNotifications()).toEqual([]);
  });

  it("summarises a batch only after every command has exited", async () => {
    const { host, runs, ui } = await setup("starting");

    runs.beginOutcomeBatch();
    await runs.start("command-1");
    await runs.start("command-2");
    runs.sealOutcomeBatch();
    await flushPromises();
    expect(sentNotifications()).toEqual([]);

    host.emitEvent(runChanged(finished("command-1", 0)));
    await flushPromises();
    expect(sentNotifications()).toEqual([]);

    host.emitEvent(runChanged(finished("command-2", 0)));
    await flushPromises();

    expect(ui.toasts.map((toast) => toast.message)).toContain("2 条命令已全部完成");
    expect(sentNotifications()).toEqual([
      { title: "项目控制台", body: "2 条命令已全部完成" },
    ]);
  });

  it("does not treat an operator stop as a completed run", async () => {
    const { host, runs } = await setup("starting");
    host.setHandlers({
      "runs.stop": () => ({
        run: finished("command-1", 0, { terminationReason: "stop requested", state: "exited" }),
      }),
    });

    await runs.start("command-1");
    host.emitEvent(
      runChanged(sampleRun({ id: "run-command-1", commandId: "command-1", state: "running" })),
    );
    await runs.stop("command-1", "run-command-1", false);
    await flushPromises();

    expect(sentNotifications()).toEqual([]);
  });
});
