import { flushPromises } from "@vue/test-utils";
import { afterEach, describe, expect, it, vi } from "vitest";

import type {
  CloseSftpSessionParams,
  ListSftpDirectoryParams,
  SftpSessionInfo,
  SftpTransfer,
  WriteSftpFileParams,
} from "../api/generated";
import {
  installFakeHost,
  sampleSftpEntry,
  sampleSftpSession,
  sampleSftpTransfer,
  type FakeHost,
  type RpcHandlers,
} from "../test/harness";
import { bytesToBase64 } from "../utils/base64";
import { useConnectionStore } from "./connection";
import { useSftpStore } from "./sftp";
import { useWorkspaceTabsStore } from "./workspaceTabs";

const SESSION_ID = "sftp-session-1";

function sessionEvent(session: SftpSessionInfo) {
  return {
    subscriptionId: "sub-1",
    topic: "sftp",
    occurredAt: "2026-08-13T08:00:00Z",
    type: "sftp.session_changed",
    payload: { session },
  } as const;
}

function transferEvent(transfer: SftpTransfer) {
  return {
    subscriptionId: "sub-1",
    topic: "sftp",
    occurredAt: "2026-08-13T08:00:00Z",
    type: "sftp.transfer_changed",
    payload: { transfer },
  } as const;
}

interface SftpFixtures {
  host: FakeHost;
  /** Every `sftp.list` the store performed, in order. */
  listCalls: ListSftpDirectoryParams[];
  writes: WriteSftpFileParams[];
}

function setup(extra: RpcHandlers = {}): SftpFixtures {
  const listCalls: ListSftpDirectoryParams[] = [];
  const writes: WriteSftpFileParams[] = [];

  const host = installFakeHost({
    "events.subscribe": () => ({ subscriptionId: "sub-1" }),
    "sftp.sessions": () => ({ items: [] }),
    "sftp.open": () =>
      ({ session: sampleSftpSession({ state: "connecting", homeDirectory: null }) }),
    "sftp.list": (params: ListSftpDirectoryParams) => {
      listCalls.push(params);
      return { path: "/root", entries: [sampleSftpEntry()] };
    },
    "sftp.write": (params: WriteSftpFileParams) => {
      writes.push(params);
      return { accepted: true };
    },
    ...extra,
  });

  return { host, listCalls, writes };
}

afterEach(() => {
  vi.useRealTimers();
});

describe("sftp store sessions", () => {
  it("opens a session and loads home once the connection comes up", async () => {
    const fixtures = setup();
    const connection = useConnectionStore();
    await connection.initialize();
    const store = useSftpStore();

    const opened = await store.openForHost("host-1");
    expect(opened.state).toBe("connecting");
    expect(fixtures.listCalls).toHaveLength(0);

    fixtures.host.emitEvent(
      sessionEvent(sampleSftpSession({ state: "connected", homeDirectory: "/root" })),
    );
    await flushPromises();

    expect(fixtures.listCalls.map((call) => call.path)[0]).toBe("/root");
    expect(fixtures.listCalls.map((call) => call.path)).toContain("/");
    const browse = store.browseOf(SESSION_ID);
    expect(browse.currentPath).toBe("/root");
    expect(browse.entries.map((entry) => entry.name)).toEqual(["app.log"]);
  });

  it("starts at the terminal cwd when one was handed over", async () => {
    const fixtures = setup();
    const connection = useConnectionStore();
    await connection.initialize();
    const store = useSftpStore();

    await store.openForHost("host-1", "~/work");
    fixtures.host.emitEvent(
      sessionEvent(sampleSftpSession({ state: "connected", homeDirectory: "/root" })),
    );
    await flushPromises();

    expect(fixtures.listCalls[0]?.path).toBe("~/work");
  });

  it("falls back to home when the heuristic cwd cannot be listed", async () => {
    const fixtures = setup({
      "sftp.list": (params: ListSftpDirectoryParams) => {
        fixtures.listCalls.push(params);
        if (params.path === "~/gone") {
          throw { code: -32400, message: "no such directory" };
        }
        return { path: "/root", entries: [sampleSftpEntry()] };
      },
    });
    const connection = useConnectionStore();
    await connection.initialize();
    const store = useSftpStore();

    await store.openForHost("host-1", "~/gone");
    fixtures.host.emitEvent(
      sessionEvent(sampleSftpSession({ state: "connected", homeDirectory: "/root" })),
    );
    await flushPromises();

    expect(fixtures.listCalls.map((call) => call.path).slice(0, 2)).toEqual(["~/gone", "/root"]);
    expect(store.browseOf(SESSION_ID).currentPath).toBe("/root");
    expect(store.browseOf(SESSION_ID).error).toBeNull();
  });

  it("reuses the live session of a host instead of stacking tabs", async () => {
    const fixtures = setup();
    const connection = useConnectionStore();
    await connection.initialize();
    const store = useSftpStore();

    await store.openForHost("host-1");
    await store.openForHost("host-1");

    const opens = fixtures.host.calls.filter((call) => call.method === "sftp.open");
    expect(opens).toHaveLength(1);
    expect(store.sessions).toHaveLength(1);
    expect(store.tabSessions).toHaveLength(1);
  });

  it("keeps a sidecar file tree off the workspace tab strip", async () => {
    const fixtures = setup();
    const connection = useConnectionStore();
    await connection.initialize();
    const store = useSftpStore();
    const workspace = useWorkspaceTabsStore();

    await store.openForHost("host-1", null, { activate: false });

    expect(fixtures.host.calls.filter((call) => call.method === "sftp.open")).toHaveLength(1);
    expect(store.sessions).toHaveLength(1);
    expect(store.tabSessions).toHaveLength(0);
    expect(store.isTabbed(SESSION_ID)).toBe(false);
    expect(workspace.selectedKey).toBeNull();
  });

  it("promotes a sidecar into a tab when the file manager is opened", async () => {
    setup();
    const connection = useConnectionStore();
    await connection.initialize();
    const store = useSftpStore();
    const workspace = useWorkspaceTabsStore();

    await store.openForHost("host-1", null, { activate: false });
    await store.openForHost("host-1");

    expect(store.tabSessions.map((session) => session.id)).toEqual([SESSION_ID]);
    expect(workspace.selectedKey).toBe(`sftp:${SESSION_ID}`);
  });

  it("duplicates a file session even when one is already live", async () => {
    let opens = 0;
    const fixtures = setup({
      "sftp.open": () => {
        opens += 1;
        return {
          session: sampleSftpSession({
            id: `sftp-session-${opens}`,
            state: "connecting",
            homeDirectory: null,
          }),
        };
      },
      "sftp.close": () => ({ accepted: true }),
    });
    const connection = useConnectionStore();
    await connection.initialize();
    const store = useSftpStore();

    const first = await store.openForHost("host-1");
    const copy = await store.duplicate(first.id);

    expect(fixtures.host.calls.filter((call) => call.method === "sftp.open")).toHaveLength(2);
    expect(copy?.id).toBe("sftp-session-2");
    expect(store.sessions.map((session) => session.id)).toEqual([
      "sftp-session-1",
      "sftp-session-2",
    ]);
  });

  it("reconnects a failed file session in the same tab slot", async () => {
    let opens = 0;
    const closed: string[] = [];
    const fixtures = setup({
      "sftp.sessions": () => ({
        items: [sampleSftpSession({ state: "failed", error: "handshake failed" })],
      }),
      "sftp.open": () => {
        opens += 1;
        return {
          session: sampleSftpSession({
            id: `sftp-session-new-${opens}`,
            state: "connecting",
            homeDirectory: null,
          }),
        };
      },
      "sftp.close": (params: CloseSftpSessionParams) => {
        closed.push(params.sessionId);
        return { accepted: true };
      },
    });
    const connection = useConnectionStore();
    await connection.initialize();
    const store = useSftpStore();
    await store.ensureLoaded();

    const opened = await store.reconnect("sftp-session-1");

    expect(opened?.id).toBe("sftp-session-new-1");
    expect(closed).toEqual(["sftp-session-1"]);
    expect(store.sessions.map((session) => session.id)).toEqual(["sftp-session-new-1"]);
    expect(store.activeSessionId).toBe("sftp-session-new-1");
    expect(fixtures.host.calls.some((call) => call.method === "sftp.open")).toBe(true);
  });
});

describe("sftp store transfers", () => {
  it("tracks transfer progress and completion from events", async () => {
    const fixtures = setup();
    const connection = useConnectionStore();
    await connection.initialize();
    const store = useSftpStore();
    await store.ensureLoaded();

    fixtures.host.emitEvent(
      transferEvent(sampleSftpTransfer({ transferredBytes: 0, state: "running" })),
    );
    fixtures.host.emitEvent(
      transferEvent(sampleSftpTransfer({ transferredBytes: 1_024, state: "running" })),
    );
    await flushPromises();

    expect(store.transfers).toHaveLength(1);
    expect(store.transfers[0]?.transferredBytes).toBe(1_024);
    expect(store.runningTransfers).toHaveLength(1);

    fixtures.host.emitEvent(
      transferEvent(sampleSftpTransfer({ transferredBytes: 2_048, state: "done" })),
    );
    await flushPromises();

    expect(store.transfers[0]?.state).toBe("done");
    expect(store.runningTransfers).toHaveLength(0);

    store.clearFinishedTransfers();
    expect(store.transfers).toHaveLength(0);
  });
});

describe("sftp store editor", () => {
  function editorSetup(): SftpFixtures {
    return setup({
      "sftp.read": () => ({
        contentBase64: bytesToBase64(new TextEncoder().encode("hello")),
        size: 5,
        modifiedAt: "2026-08-13T07:00:00Z",
      }),
    });
  }

  it("auto-saves once, one second after typing stops", async () => {
    vi.useFakeTimers();
    const fixtures = editorSetup();
    const store = useSftpStore();

    await store.openFile(SESSION_ID, sampleSftpEntry());
    expect(store.editor?.content).toBe("hello");
    expect(store.editor?.status).toBe("saved");

    store.updateEditorContent("hello w");
    expect(store.editor?.status).toBe("dirty");
    await vi.advanceTimersByTimeAsync(500);
    // 连续输入：前一次的定时器被重置，只保存最终内容。
    store.updateEditorContent("hello world");
    await vi.advanceTimersByTimeAsync(999);
    expect(fixtures.writes).toHaveLength(0);

    await vi.advanceTimersByTimeAsync(1);
    expect(fixtures.writes).toHaveLength(1);
    expect(atob(fixtures.writes[0]?.contentBase64 ?? "")).toBe("hello world");
    expect(fixtures.writes[0]?.path).toBe("/root/app.log");
    expect(store.editor?.status).toBe("saved");
  });

  it("saves immediately on demand and skips redundant writes", async () => {
    const fixtures = editorSetup();
    const store = useSftpStore();
    await store.openFile(SESSION_ID, sampleSftpEntry());

    // 没有修改时 Ctrl+S 不应产生写请求。
    await store.saveEditor();
    expect(fixtures.writes).toHaveLength(0);

    store.updateEditorContent("changed");
    await store.saveEditor();
    expect(fixtures.writes).toHaveLength(1);
    expect(store.editor?.status).toBe("saved");
  });

  it("keeps the editor open when closing fails to save", async () => {
    const fixtures = setup({
      "sftp.read": () => ({
        contentBase64: bytesToBase64(new TextEncoder().encode("hello")),
        size: 5,
        modifiedAt: null,
      }),
      "sftp.write": () => {
        throw { code: -32400, message: "connection lost" };
      },
    });
    const store = useSftpStore();
    await store.openFile(SESSION_ID, sampleSftpEntry());
    store.updateEditorContent("changed");

    await store.closeEditor();

    expect(store.editor).not.toBeNull();
    expect(store.editor?.status).toBe("failed");
    expect(fixtures.writes).toHaveLength(0);
  });

  it("refuses to open binary content and points at download", async () => {
    setup({
      "sftp.read": () => ({
        contentBase64: bytesToBase64(new Uint8Array([0x7f, 0x45, 0x4c, 0x46, 0x00, 0x01])),
        size: 6,
        modifiedAt: null,
      }),
    });
    const store = useSftpStore();

    await store.openFile(SESSION_ID, sampleSftpEntry({ name: "app.bin" }));

    expect(store.editor).toBeNull();
  });
});
