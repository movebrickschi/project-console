import { flushPromises, mount, type VueWrapper } from "@vue/test-utils";
import { describe, expect, it } from "vitest";
import { createMemoryHistory, createRouter, type Router } from "vue-router";

import type { Run } from "../api/generated";
import { installFakeHost, sampleCommand, sampleProject, sampleRun } from "../test/harness";
import {
  selectOptionLabels,
  selectOptionValues,
  selectValue,
  setSelect,
} from "../test/select";
import RunsView from "./RunsView.vue";

const blank = { template: "<div />" };

function testRouter(): Router {
  return createRouter({
    history: createMemoryHistory(),
    routes: [
      { path: "/runs", name: "runs", component: blank },
      { path: "/projects/:projectId", name: "project-detail", component: blank },
    ],
  });
}

/** A time on today's local calendar day, which is what the filter reads. */
function todayAt(hour: number): string {
  const moment = new Date();
  moment.setHours(hour, 0, 0, 0);
  return moment.toISOString();
}

/** Three runs of one command: a clean one today, a failed one today, an older
 *  failure. Between them every filter has something to keep and something to
 *  drop. Newest first is the order the picker shows them in. */
function installHistory(runs: Run[]): void {
  installFakeHost({
    "projects.list": () => ({ items: [sampleProject()], total: 1 }),
    "commands.list": () => ({ items: [sampleCommand()] }),
    "runs.list": () => ({ items: runs }),
  });
}

const CLEAN_TODAY = sampleRun({
  id: "run-clean",
  state: "exited",
  exitCode: 0,
  startedAt: todayAt(11),
});
const FAILED_TODAY = sampleRun({
  id: "run-failed",
  state: "exited",
  exitCode: 1,
  startedAt: todayAt(10),
});
const FAILED_EARLIER = sampleRun({
  id: "run-old",
  state: "failed",
  exitCode: null,
  startedAt: "2026-07-30T10:00:00Z",
});

async function offeredRuns(wrapper: VueWrapper): Promise<string[]> {
  return selectOptionValues(wrapper, "run-select");
}

function selectedRun(wrapper: VueWrapper): string {
  return selectValue(wrapper, "run-select");
}

async function clickFilter(wrapper: VueWrapper, label: string): Promise<void> {
  const chip = wrapper.findAll(".tag--button").find((button) => button.text() === label);
  await chip?.trigger("click");
}

async function mountView(router: Router) {
  await router.push({ name: "runs" });
  await router.isReady();
  const wrapper = mount(RunsView, {
    global: {
      plugins: [router],
      // The log surface has its own tests, and it would otherwise pull the log
      // reads of whichever run this view selected into every case here. The
      // stub still renders the slot, which is where the toolbar action lives.
      stubs: { LogViewer: { template: "<div><slot name='title-actions' /></div>" } },
    },
  });
  await flushPromises();
  return wrapper;
}

describe("RunsView", () => {
  it("opens the command a log came from, in its own project", async () => {
    installFakeHost({
      "projects.list": () => ({ items: [sampleProject({ id: "project-9" })], total: 1 }),
      "commands.list": () => ({
        items: [sampleCommand({ id: "command-7", projectId: "project-9" })],
      }),
      "runs.list": () => ({ items: [sampleRun({ commandId: "command-7" })] }),
    });
    const router = testRouter();
    const wrapper = await mountView(router);

    const shortcut = wrapper.findAll("button").find((button) => button.text() === "查看命令");
    expect(shortcut?.attributes("title")).toBe("在项目「示例项目」中定位命令「开发服务」");

    await shortcut?.trigger("click");
    await flushPromises();

    // The command id travels as a query so the project view can point at the
    // row, and so a reload of that address still lands on it.
    expect(router.currentRoute.value.name).toBe("project-detail");
    expect(router.currentRoute.value.params["projectId"]).toBe("project-9");
    expect(router.currentRoute.value.query["commandId"]).toBe("command-7");
  });

  it("offers no shortcut while there is no command to open", async () => {
    installFakeHost({
      "projects.list": () => ({ items: [], total: 0 }),
    });
    const wrapper = await mountView(testRouter());

    expect(wrapper.text()).toContain("还没有可观察的命令");
    expect(wrapper.findAll("button").some((button) => button.text() === "查看命令")).toBe(false);
  });

  it("narrows the run picker to the runs that did not end cleanly", async () => {
    installHistory([CLEAN_TODAY, FAILED_TODAY, FAILED_EARLIER]);
    const wrapper = await mountView(testRouter());

    expect(await offeredRuns(wrapper)).toEqual(["run-clean", "run-failed", "run-old"]);
    expect(selectedRun(wrapper)).toBe("run-clean");

    await clickFilter(wrapper, "失败");

    // `failed` and a non-zero exit are the same thing to whoever is reading the
    // list, so both stay and the clean run goes.
    expect(await offeredRuns(wrapper)).toEqual(["run-failed", "run-old"]);
    // The run that was selected is the one the filter just hid; leaving it
    // selected would show a log the picker no longer admits to having.
    expect(selectedRun(wrapper)).toBe("run-failed");
  });

  it("opens on what is running, and on everything when nothing is", async () => {
    const idle = sampleCommand({ id: "command-2", name: "打包" });
    const handlers = (latest: Run[]) => ({
      "projects.list": () => ({ items: [sampleProject()], total: 1 }),
      "commands.list": () => ({ items: [sampleCommand(), idle] }),
      "runs.list": () => ({ items: latest }),
    });

    installFakeHost(handlers([sampleRun({ id: "run-live", state: "running" })]));
    const busy = await mountView(testRouter());
    expect(selectValue(busy, "command-status")).toBe("active");
    expect(busy.findAll(".command-name").map((name) => name.text())).toEqual(["开发服务"]);

    // Nothing running: opening on an empty list would read as a broken page
    // rather than as a filter that happens to match nothing.
    installFakeHost(handlers([sampleRun({ id: "run-done", state: "exited", exitCode: 0 })]));
    const quiet = await mountView(testRouter());
    expect(selectValue(quiet, "command-status")).toBe("all");
    expect(quiet.findAll(".command-name")).toHaveLength(2);
  });

  it("narrows the command list by status, and counts what each status holds", async () => {
    const failing = sampleCommand({ id: "command-2", name: "打包" });
    const neverRun = sampleCommand({ id: "command-3", name: "停止" });
    installFakeHost({
      "projects.list": () => ({ items: [sampleProject()], total: 1 }),
      "commands.list": () => ({ items: [sampleCommand(), failing, neverRun] }),
      "runs.list": (params) => {
        const commandId = (params as { commandId: string | null }).commandId;
        const all = [
          sampleRun({ id: "run-live", state: "running" }),
          sampleRun({ id: "run-broken", commandId: failing.id, state: "failed", exitCode: 2 }),
        ];
        return { items: commandId === null ? all : all.filter((r) => r.commandId === commandId) };
      },
    });
    const wrapper = await mountView(testRouter());

    // A command's latest run lands in exactly one status, so these add up.
    expect(await selectOptionLabels(wrapper, "command-status")).toEqual([
      "全部 (3)",
      "活动中 (1)",
      "已完成 (0)",
      "失败 (1)",
      "未运行 (1)",
    ]);

    await setSelect(wrapper, "command-status", "failed");
    const listed = wrapper.findAll(".command-name").map((name) => name.text());
    expect(listed).toEqual(["打包"]);

    await setSelect(wrapper, "command-status", "succeeded");
    expect(wrapper.text()).toContain("没有处于该状态的命令");
  });

  it("reads the selected command's own history rather than its share of the project's", async () => {
    const quiet = sampleCommand({ id: "command-quiet", name: "构建" });
    const ownHistory = [
      sampleRun({ id: "run-quiet", commandId: quiet.id, state: "exited", exitCode: 0 }),
    ];
    const host = installFakeHost({
      "projects.list": () => ({ items: [sampleProject()], total: 1 }),
      "commands.list": () => ({ items: [sampleCommand(), quiet] }),
      // A neighbour that restarts in a loop has taken the whole project-wide
      // budget of newest runs, so this response knows nothing about the quiet
      // command at all.
      "runs.list": (params) =>
        (params as { commandId: string | null }).commandId === quiet.id
          ? { items: ownHistory }
          : { items: [FAILED_TODAY] },
    });
    const wrapper = await mountView(testRouter());

    const pick = wrapper.findAll("button").find((button) => button.text().includes("构建"));
    await pick?.trigger("click");
    await flushPromises();

    expect(await offeredRuns(wrapper)).toEqual(["run-quiet"]);
    expect(host.calls).toContainEqual({
      method: "runs.list",
      params: { projectId: null, commandId: quiet.id, activeOnly: false, limit: 20 },
    });
  });

  it("names each run's outcome rather than reciting its protocol state", async () => {
    installHistory([CLEAN_TODAY, FAILED_TODAY, FAILED_EARLIER]);
    const wrapper = await mountView(testRouter());

    const offered = await selectOptionLabels(wrapper, "run-select");
    // The same words the badge beside the picker uses, down to "已完成" for the
    // run whose state is the same `exited` as the one that failed.
    expect(offered[0]).toContain("已完成");
    expect(offered[1]).toContain("已退出 · 1");
    expect(offered[2]).toContain("失败");
    expect(offered.join("\n")).not.toContain("exited");
  });

  it("combines the filters rather than replacing one with the other", async () => {
    installHistory([CLEAN_TODAY, FAILED_TODAY, FAILED_EARLIER]);
    const wrapper = await mountView(testRouter());

    await clickFilter(wrapper, "今天");
    expect(await offeredRuns(wrapper)).toEqual(["run-clean", "run-failed"]);

    await clickFilter(wrapper, "失败");
    expect(await offeredRuns(wrapper)).toEqual(["run-failed"]);

    await clickFilter(wrapper, "今天");
    expect(await offeredRuns(wrapper)).toEqual(["run-failed", "run-old"]);
  });

  it("keeps the switch on screen when a filter matches nothing", async () => {
    installHistory([CLEAN_TODAY]);
    const wrapper = await mountView(testRouter());

    await clickFilter(wrapper, "失败");

    expect(wrapper.find("#run-select").exists()).toBe(false);
    expect(wrapper.text()).toContain("1 条运行都不符合筛选条件");
    // Hiding the filter along with its results would leave no way back.
    expect(wrapper.findAll(".tag--button").map((chip) => chip.text())).toEqual(["失败", "今天"]);
  });

  it("shows a retryable error instead of an empty page when the lists fail", async () => {
    let down = true;
    installFakeHost({
      "projects.list": () => {
        if (down) {
          throw { code: -32000, message: "daemon busy" };
        }
        return { items: [sampleProject()], total: 1 };
      },
      "commands.list": () => ({ items: [sampleCommand()] }),
      "runs.list": () => ({ items: [] }),
    });
    const wrapper = await mountView(testRouter());

    expect(wrapper.text()).toContain("daemon busy");
    expect(wrapper.text()).not.toContain("还没有可观察的命令");

    down = false;
    const retry = wrapper.findAll("button").find((button) => button.text() === "重试");
    await retry?.trigger("click");
    await flushPromises();
    expect(wrapper.text()).not.toContain("daemon busy");
    expect(wrapper.find(".layout").exists()).toBe(true);
  });
});
