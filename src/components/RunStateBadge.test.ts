import { mount } from "@vue/test-utils";
import { describe, expect, it } from "vitest";

import { sampleRun } from "../test/harness";
import RunStateBadge from "./RunStateBadge.vue";

function badge(run: ReturnType<typeof sampleRun> | null, inspectable = false) {
  return mount(RunStateBadge, { props: { run, inspectable } });
}

describe("RunStateBadge", () => {
  it("names a clean finish and puts the exit code on everything else", () => {
    // The state name alone made a successful build read as if it had quit.
    const finished = badge(sampleRun({ state: "exited", exitCode: 0, pid: null }));
    expect(finished.text()).toBe("已完成");

    // A forced stop lands in `exited` too, and there the code is the only thing
    // that says the run did not get to finish.
    const stopped = badge(sampleRun({ state: "exited", exitCode: 1, pid: null }));
    expect(stopped.text()).toBe("已退出 · 1");

    const failed = badge(sampleRun({ state: "failed", exitCode: 101, pid: null }));
    expect(failed.text()).toBe("失败 · 101");
  });

  it("keeps green for live runs and gives every terminal state its own colour", () => {
    expect(badge(sampleRun({ state: "running" })).classes()).toContain("badge--running");

    const clean = badge(sampleRun({ state: "exited", exitCode: 0, pid: null }));
    expect(clean.classes()).toContain("badge--done");
    expect(clean.classes()).not.toContain("badge--running");

    // A forced stop also lands in `exited`, but it is not a build that worked.
    const forced = badge(sampleRun({ state: "exited", exitCode: 1, pid: null }));
    expect(forced.classes()).toContain("badge--stopped");

    const failed = badge(sampleRun({ state: "failed", exitCode: 101, pid: null }));
    expect(failed.classes()).toContain("badge--error");

    // Never ran reads as absence, not as a run that stopped.
    expect(badge(null).classes()).toContain("badge--idle");
  });

  it("beats the dot only while a run still owns a process", () => {
    const dot = (run: Parameters<typeof badge>[0]) => badge(run).find(".badge-dot").classes();

    expect(dot(sampleRun({ state: "running" }))).toContain("badge-dot--live");
    expect(dot(sampleRun({ state: "stopping" }))).toContain("badge-dot--live");
    expect(dot(sampleRun({ state: "exited", exitCode: 0, pid: null }))).not.toContain(
      "badge-dot--live",
    );
    expect(dot(null)).toContain("badge-dot--hollow");
  });

  it("falls back to the state alone while a run has no exit code", () => {
    expect(badge(sampleRun({ state: "running" })).text()).toBe("运行中");
    expect(badge(null).text()).toBe("未运行");
  });

  it("leads to the log once asked to, and stays inert everywhere else", async () => {
    const failed = sampleRun({ state: "failed", exitCode: 1, pid: null });

    // The runs view renders this badge inside the button that selects a
    // command; a button nested in a button would swallow that click.
    expect(badge(failed).element.tagName).toBe("SPAN");

    const link = badge(failed, true);
    expect(link.element.tagName).toBe("BUTTON");
    await link.trigger("click");
    expect(link.emitted("inspect")).toHaveLength(1);

    // Nothing ran, so there is no log to offer even where the shortcut is on.
    const never = badge(null, true);
    expect(never.element.tagName).toBe("SPAN");
    expect(never.classes()).not.toContain("badge--link");
  });
});
