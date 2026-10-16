import { flushPromises, mount } from "@vue/test-utils";
import { describe, expect, it, vi } from "vitest";

import type { LogEntry, LogStream, TailLogsParams } from "../api/generated";
import { useConnectionStore } from "../stores/connection";
import { installFakeHost, type FakeHost } from "../test/harness";
import { parseAnsi } from "../utils/ansi";
import { setSelect } from "../test/select";
import LogViewer from "./LogViewer.vue";

// Counts parses without changing what they return.
vi.mock("../utils/ansi", async (importOriginal) => {
  const actual = await importOriginal<typeof import("../utils/ansi")>();
  return { ...actual, parseAnsi: vi.fn(actual.parseAnsi) };
});

interface Fixtures {
  host: FakeHost;
  tails: TailLogsParams[];
  unsubscribed: string[];
  subscribed: { topics: string[]; runIds: string[] }[];
}

function entry(seq: number, text: string, stream: LogStream = "stdout"): LogEntry {
  return {
    runId: "run-1",
    seq,
    occurredAt: "2026-07-30T10:00:00Z",
    stream,
    text,
  };
}

function setup(options: {
  history?: LogEntry[];
  gap?: { firstMissingSeq: number; lastMissingSeq: number } | null;
  backfill?: LogEntry[];
} = {}): Fixtures {
  const tails: TailLogsParams[] = [];
  const unsubscribed: string[] = [];
  const subscribed: { topics: string[]; runIds: string[] }[] = [];
  let subscriptionCounter = 0;

  const host = installFakeHost({
    "events.subscribe": (params: { topics: string[]; runIds: string[] }) => {
      // Only the viewer's log subscriptions are asserted; the shell also
      // subscribes to the project, command, run and daemon topics.
      if (!params.topics.includes("logs")) {
        return { subscriptionId: "subscription-global" };
      }
      subscribed.push(params);
      subscriptionCounter += 1;
      return { subscriptionId: `subscription-${subscriptionCounter}` };
    },
    "events.unsubscribe": (params: { subscriptionId: string }) => {
      unsubscribed.push(params.subscriptionId);
      return { accepted: true };
    },
    "logs.tail": (params: TailLogsParams) => {
      tails.push(params);
      const isBackfill = params.afterSeq !== null;
      const entries = isBackfill ? (options.backfill ?? []) : (options.history ?? []);
      return {
        entries,
        firstSeq: entries[0]?.seq ?? null,
        entriesLast: null,
        lastSeq: entries.at(-1)?.seq ?? null,
        gap: isBackfill ? null : (options.gap ?? null),
      };
    },
  });

  return { host, tails, unsubscribed, subscribed };
}

async function mountViewer(runId: string | null = "run-1") {
  const connection = useConnectionStore();
  await connection.initialize();
  const wrapper = mount(LogViewer, { props: { runId, title: "开发服务" } });
  await flushPromises();
  return wrapper;
}

function appendBatch(host: FakeHost, entries: LogEntry[]): void {
  host.emitEvent({
    subscriptionId: "subscription-1",
    topic: "logs:run-1",
    occurredAt: "2026-07-30T10:00:01Z",
    type: "log.appended",
    payload: { batch: { runId: "run-1", entries } },
  });
}

async function settle(): Promise<void> {
  await new Promise((resolve) => setTimeout(resolve, 120));
  await flushPromises();
}

describe("LogViewer", () => {
  it("subscribes before reading history and renders the tail", async () => {
    const fixtures = setup({
      history: [entry(1, "启动完成"), entry(2, "warning", "stderr")],
    });

    const wrapper = await mountViewer();

    expect(fixtures.subscribed).toEqual([{ topics: ["logs"], runIds: ["run-1"] }]);
    expect(fixtures.tails).toEqual([{ runId: "run-1", afterSeq: null, limit: 2_000 }]);
    // The subscription is installed first so nothing slips through the gap.
    expect(
      fixtures.host.calls.findIndex((call) => call.method === "events.subscribe"),
    ).toBeLessThan(fixtures.host.calls.findIndex((call) => call.method === "logs.tail"));
    expect(wrapper.text()).toContain("启动完成");
    expect(wrapper.text()).toContain("2 / 2 行");
  });

  it("keeps only a small window of rows rendered for a large log", async () => {
    const history = Array.from({ length: 5_000 }, (_, index) =>
      entry(index + 1, `line-${index + 1}`),
    );
    setup({ history });

    const wrapper = await mountViewer();

    const rendered = wrapper.findAll(".line");
    expect(wrapper.text()).toContain("5000 / 5000 行");
    expect(rendered.length).toBeGreaterThan(0);
    expect(rendered.length).toBeLessThan(80);
    // The spacer keeps the scrollbar proportional to the full buffer.
    expect(wrapper.get(".spacer").attributes("style")).toContain("height: 90000px");
  });

  it("holds the horizontal extent of the whole log while scrolling through it", async () => {
    const history = [
      entry(1, "x".repeat(300)),
      ...Array.from({ length: 200 }, (_, index) => entry(index + 2, "short")),
    ];
    setup({ history });
    const wrapper = await mountViewer();

    const extent = () => wrapper.get(".rows").attributes("style") ?? "";
    expect(extent()).toContain("300ch");

    const viewport = wrapper.get(".viewport");
    (viewport.element as HTMLElement).scrollTop = 1_800;
    await viewport.trigger("scroll");
    await flushPromises();

    // The one long line is no longer rendered. Sizing the row area from the
    // window alone let the extent collapse here, which clamped any sideways
    // scroll position and took the horizontal scrollbar with it.
    expect(wrapper.findAll(".line .seq").map((node) => node.text())).not.toContain("1");
    expect(extent()).toContain("300ch");
  });

  it("selects every filtered row on select-all, not just the rendered ones", async () => {
    const history = Array.from({ length: 3_000 }, (_, index) => entry(index + 1, `line-${index + 1}`));
    setup({ history });
    const wrapper = await mountViewer();

    // Fewer than a hundred rows exist in the DOM, so a native select-all could
    // never reach the rest. Selection is held as sequence numbers instead.
    expect(wrapper.findAll(".line").length).toBeLessThan(3_000);

    await wrapper.get(".viewport").trigger("keydown", { key: "a", ctrlKey: true });

    expect(wrapper.text()).toContain("已选 3000 行");
  });

  it("copies the selected rows without their escape sequences", async () => {
    const writeText = vi.fn(() => Promise.resolve());
    Object.defineProperty(navigator, "clipboard", { configurable: true, value: { writeText } });
    setup({ history: [entry(1, "\u001b[31m失败\u001b[0m"), entry(2, "结束")] });
    const wrapper = await mountViewer();

    await wrapper.get(".viewport").trigger("keydown", { key: "a", ctrlKey: true });
    await wrapper.get(".viewport").trigger("keydown", { key: "c", ctrlKey: true });
    await flushPromises();

    expect(writeText).toHaveBeenCalledWith("失败\n结束");
  });

  it("copies the whole filtered log when nothing is selected", async () => {
    const writeText = vi.fn(() => Promise.resolve());
    Object.defineProperty(navigator, "clipboard", { configurable: true, value: { writeText } });
    setup({ history: [entry(1, "out", "stdout"), entry(2, "err", "stderr")] });
    const wrapper = await mountViewer();

    await setSelect(wrapper, "log-stream", "stderr");
    const copy = wrapper.findAll("button").find((button) => button.text() === "复制");
    await copy?.trigger("click");
    await flushPromises();

    // The filter is what the reader is looking at, so it bounds the copy too.
    expect(writeText).toHaveBeenCalledWith("err");
  });

  it("drops the row selection once a drag starts in the text", async () => {
    setup({ history: [entry(1, "one"), entry(2, "two")] });
    const wrapper = await mountViewer();

    await wrapper.get(".viewport").trigger("keydown", { key: "a", ctrlKey: true });
    expect(wrapper.text()).toContain("已选 2 行");

    // Two live selections would leave copy with no way to tell which was meant.
    await wrapper.get(".line .text").trigger("pointerdown");

    expect(wrapper.text()).not.toContain("已选");
  });

  it("sizes the sequence column to the digits in use", async () => {
    setup({ history: Array.from({ length: 1_200 }, (_, index) => entry(index + 1, "line")) });
    const wrapper = await mountViewer();

    // Fixed at the width of the longest run anyone might open, the column spent
    // most of itself on empty space and read as an indent on the whole log.
    expect(wrapper.attributes("style")).toContain("--log-seq-width: 4ch");
  });

  it("parses a line once however often the window is rebuilt around it", async () => {
    const history = Array.from({ length: 400 }, (_, index) =>
      entry(index + 1, `line-${index + 1}`),
    );
    setup({ history });
    const wrapper = await mountViewer();

    const parsed = vi.mocked(parseAnsi);
    parsed.mockClear();

    const viewport = wrapper.get(".viewport");
    for (const top of [900, 1_800, 900, 0]) {
      (viewport.element as HTMLElement).scrollTop = top;
      await viewport.trigger("scroll");
      await flushPromises();
    }

    // Parsing from the template ran an escape scan and built a fresh object per
    // segment for every rendered row on every render, right on the scroll path.
    // Rows never change once received, so scrolling back over one must not
    // parse it again.
    const lines = parsed.mock.calls.map(([line]) => line);
    expect(lines.length).toBeGreaterThan(0);
    expect(new Set(lines).size).toBe(lines.length);
  });

  it("coalesces high frequency batches into one update", async () => {
    const fixtures = setup({ history: [] });
    const wrapper = await mountViewer();

    for (let index = 0; index < 40; index += 1) {
      appendBatch(fixtures.host, [entry(index + 1, `burst-${index + 1}`)]);
    }
    // Nothing is applied before the flush window elapses.
    expect(wrapper.text()).toContain("0 / 0 行");

    await settle();
    expect(wrapper.text()).toContain("40 / 40 行");
    expect(wrapper.text()).toContain("最新序号 40");
  });

  it("recovers a reported gap by reading missing sequences back", async () => {
    const fixtures = setup({
      history: [entry(1, "first")],
      backfill: [entry(2, "recovered-2"), entry(3, "recovered-3")],
    });
    const wrapper = await mountViewer();
    fixtures.tails.length = 0;

    fixtures.host.emitEvent({
      subscriptionId: "subscription-1",
      topic: "logs:run-1",
      occurredAt: "2026-07-30T10:00:02Z",
      type: "log.gap",
      payload: { gap: { runId: "run-1", firstMissingSeq: 2, lastMissingSeq: 3 } },
    });
    await settle();

    expect(fixtures.tails).toEqual([{ runId: "run-1", afterSeq: 1, limit: 5_000 }]);
    expect(wrapper.text()).toContain("recovered-3");
    expect(wrapper.text()).toContain("处日志缺口");
  });

  it("backfills when a live batch skips sequences", async () => {
    const fixtures = setup({
      history: [entry(1, "first")],
      backfill: [entry(2, "filled-2"), entry(3, "filled-3")],
    });
    const wrapper = await mountViewer();
    fixtures.tails.length = 0;

    appendBatch(fixtures.host, [entry(4, "live-4")]);
    await settle();

    expect(fixtures.tails).toEqual([{ runId: "run-1", afterSeq: 1, limit: 5_000 }]);
    expect(wrapper.findAll(".line .seq").map((node) => node.text())).toEqual([
      "1",
      "2",
      "3",
      "4",
    ]);
  });

  it("filters by stream, searches text and clears the view only", async () => {
    const fixtures = setup({
      history: [
        entry(1, "http listening"),
        entry(2, "database error", "stderr"),
        entry(3, "process exited", "system"),
      ],
    });
    const wrapper = await mountViewer();

    await setSelect(wrapper, "log-stream", "stderr");
    await flushPromises();
    expect(wrapper.text()).toContain("database error");
    expect(wrapper.text()).not.toContain("http listening");
    expect(wrapper.text()).toContain("1 / 3 行");

    await setSelect(wrapper, "log-stream", "all");
    await wrapper.get("#log-search").setValue("EXIT");
    await flushPromises();
    expect(wrapper.text()).toContain("process exited");
    expect(wrapper.text()).not.toContain("database error");

    await wrapper.get("#log-search").setValue("");
    await flushPromises();
    const clear = wrapper.findAll("button").find((button) => button.text() === "清屏");
    await clear?.trigger("click");
    await flushPromises();

    expect(wrapper.text()).toContain("0 / 0 行");
    // Clearing is a view action; the daemon is never asked to delete anything.
    expect(fixtures.host.calls.some((call) => call.method === "logs.tail" && call.params === null))
      .toBe(false);
  });

  it("pauses and resumes tail following", async () => {
    const fixtures = setup({ history: [entry(1, "first")] });
    const wrapper = await mountViewer();

    const followButton = () =>
      wrapper.findAll("button").find((button) => button.text().includes("跟随尾部"))
      ?? wrapper.findAll("button").find((button) => button.text().includes("已暂停"));

    expect(followButton()?.attributes("aria-pressed")).toBe("true");
    await followButton()?.trigger("click");
    await flushPromises();
    expect(followButton()?.attributes("aria-pressed")).toBe("false");
    expect(wrapper.text()).toContain("已暂停滚动");

    appendBatch(fixtures.host, [entry(2, "while paused")]);
    await settle();
    // Paused only stops auto scrolling; rows keep arriving.
    expect(wrapper.text()).toContain("while paused");
  });

  it("cancels the previous subscription when the run changes", async () => {
    const fixtures = setup({ history: [entry(1, "first")] });
    const wrapper = await mountViewer();

    await wrapper.setProps({ runId: "run-2" });
    await flushPromises();

    expect(fixtures.unsubscribed).toEqual(["subscription-1"]);
    expect(fixtures.subscribed.at(-1)).toEqual({ topics: ["logs"], runIds: ["run-2"] });
    expect(fixtures.tails.at(-1)?.runId).toBe("run-2");
  });

  it("re-opens the run after a reconnect", async () => {
    const fixtures = setup({ history: [entry(1, "first")] });
    const wrapper = await mountViewer();
    const connection = useConnectionStore();
    fixtures.subscribed.length = 0;

    // A reconnect is a fresh daemon session: both epochs move.
    connection.$patch({
      sessionEpoch: connection.sessionEpoch + 1,
      daemonEpoch: connection.daemonEpoch + 1,
    });
    await flushPromises();
    await settle();

    expect(fixtures.subscribed).toEqual([{ topics: ["logs"], runIds: ["run-1"] }]);
    expect(wrapper.text()).toContain("first");
  });

  it("stays responsive and bounded under a 25k line flood", async () => {
    const fixtures = setup({ history: [] });
    const wrapper = await mountViewer();

    const started = Date.now();
    let seq = 0;
    for (let batch = 0; batch < 100; batch += 1) {
      const entries = Array.from({ length: 250 }, () => {
        seq += 1;
        return entry(seq, `flood-${seq}`);
      });
      appendBatch(fixtures.host, entries);
    }
    await settle();
    const elapsed = Date.now() - started;

    expect(seq).toBe(25_000);
    // The view buffer is bounded; older rows stay readable through logs.tail.
    expect(wrapper.text()).toContain("20000 / 20000 行");
    expect(wrapper.text()).toContain("最新序号 25000");
    expect(wrapper.text()).toContain("视图仅保留最近的日志行");
    expect(wrapper.findAll(".line").length).toBeLessThan(80);
    expect(elapsed).toBeLessThan(5_000);
  });

  it("keeps sequence order when a backfill overlaps rows already shown", async () => {
    const fixtures = setup({
      history: [entry(3, "third"), entry(4, "fourth")],
      // Overlaps 3 and 4, which the fast append path must not accept blindly.
      backfill: [entry(1, "first"), entry(2, "second"), entry(3, "third"), entry(4, "fourth")],
    });
    const wrapper = await mountViewer();

    fixtures.host.emitEvent({
      subscriptionId: "subscription-1",
      topic: "logs:run-1",
      occurredAt: "2026-07-30T10:00:02Z",
      type: "log.gap",
      payload: { gap: { runId: "run-1", firstMissingSeq: 1, lastMissingSeq: 2 } },
    });
    await settle();

    expect(wrapper.findAll(".line .seq").map((node) => node.text())).toEqual([
      "1",
      "2",
      "3",
      "4",
    ]);
    expect(wrapper.text()).toContain("4 / 4 行");
  });

  it("renders ANSI styling as inert styled spans", async () => {
    setup({ history: [entry(1, "\u001b[1;31mfatal\u001b[0m done")] });
    const wrapper = await mountViewer();

    const spans = wrapper.get(".line .text").findAll("span");
    expect(spans.length).toBeGreaterThan(1);
    expect(spans[0]?.text()).toBe("fatal");
    expect(spans[0]?.attributes("style")).toContain("font-weight: 700");
    expect(wrapper.get(".line .text").text()).not.toContain("\u001b");
  });
});
