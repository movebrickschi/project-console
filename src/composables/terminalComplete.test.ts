import { flushPromises, mount } from "@vue/test-utils";
import { describe, expect, it } from "vitest";

import { installFakeHost, sampleSshSession } from "../test/harness";
import { useTerminalComplete, type CompleteTerminal } from "./terminalComplete";

function setup(
  paths: { name: string; path: string; isDir: boolean }[] = [],
  listed: string[] = [],
) {
  installFakeHost({
    "ssh.historyList": () => ({
      items: [
        {
          id: "h1",
          hostId: "host-1",
          kind: "command",
          value: "tail -f app.log",
          usedAt: "2026-09-01T00:00:00Z",
          useCount: 3,
        },
      ],
    }),
    "ssh.listPaths": (params: { path: string }) => {
      listed.push(params.path);
      return { path: params.path, entries: paths };
    },
  });
}

function mountComplete() {
  const sent: string[] = [];
  const session = sampleSshSession();
  let api: ReturnType<typeof useTerminalComplete> | undefined;
  mount({
    setup() {
      api = useTerminalComplete({
        session: () => session,
        active: () => true,
        cwd: () => "/var/log",
        send: (data) => {
          sent.push(data);
        },
      });
      return api;
    },
    template: "<div />",
  });
  if (api === undefined) {
    throw new Error("expected complete api");
  }
  return { api, sent };
}

describe("useTerminalComplete", () => {
  it("shows history and flags while typing, then Tab inserts the suffix", async () => {
    setup();
    const { api, sent } = mountComplete();
    await flushPromises();

    api.handleData("tail");
    await flushPromises();

    expect(api.open.value).toBe(true);
    expect(api.items.value[0]?.label).toBe("tail -f app.log");
    expect(api.items.value.some((item) => item.label === "-f")).toBe(true);

    const tab = new KeyboardEvent("keydown", { key: "Tab", cancelable: true });
    expect(api.handleKey(tab)).toBe(false);
    expect(sent).toEqual([" -f app.log"]);
  });

  it("lets Enter reach the shell and closes after Esc", async () => {
    setup();
    const { api, sent } = mountComplete();
    await flushPromises();
    api.handleData("tail");

    const enter = new KeyboardEvent("keydown", { key: "Enter", cancelable: true });
    expect(api.handleKey(enter)).toBe(true);
    expect(sent).toEqual([]);

    const esc = new KeyboardEvent("keydown", { key: "Escape", cancelable: true });
    expect(api.handleKey(esc)).toBe(false);
    expect(api.open.value).toBe(false);
  });

  it("stays closed on the alternate screen so vim does not get an overlay", async () => {
    setup();
    const { api } = mountComplete();
    await flushPromises();

    const wrap = document.createElement("div");
    const host = document.createElement("div");
    document.body.append(wrap, host);
    const terminal: CompleteTerminal = {
      cols: 80,
      rows: 24,
      buffer: {
        active: {
          cursorX: 8,
          cursorY: 0,
          baseY: 12,
          type: "alternate",
          getLine: () => ({ translateToString: () => "  12 foo" }),
        },
      },
      onCursorMove: () => ({ dispose() {} }),
    };
    api.attach(terminal, wrap, host);
    api.handleData("tail");
    expect(api.open.value).toBe(false);
    wrap.remove();
    host.remove();
  });

  it("lists cwd log files after tail -f", async () => {
    const listed: string[] = [];
    setup(
      [
        { name: "app.log", path: "/var/log/app.log", isDir: false },
        { name: "bin", path: "/var/log/bin", isDir: true },
      ],
      listed,
    );
    const { api } = mountComplete();
    await flushPromises();
    api.handleData("tail -f ");
    await new Promise((resolve) => {
      window.setTimeout(resolve, 220);
    });
    await flushPromises();
    expect(listed[0]).toBe("/var/log");
    expect(api.items.value.some((item) => item.label === "app.log")).toBe(true);
    expect(api.items.value.some((item) => item.label === "bin")).toBe(false);
    expect(api.items.value.find((item) => item.label === "app.log")?.insert).toBe(
      "tail -f app.log ",
    );
  });
});
