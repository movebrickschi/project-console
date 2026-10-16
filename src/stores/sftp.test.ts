import { flushPromises } from "@vue/test-utils";
import { afterEach, describe, expect, it, vi } from "vitest";

import type {
  ChmodSftpParams,
  CloseSftpSessionParams,
  CreateSftpEntryParams,
  DeleteSftpEntryParams,
  ListSftpDirectoryParams,
  RenameSftpParams,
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
import { base64ToBytes, bytesToBase64 } from "../utils/base64";
import { useConnectionStore } from "./connection";
import { AUTO_SAVE_DELAY_MS, useSftpStore } from "./sftp";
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
      return {
        size: base64ToBytes(params.contentBase64).length,
        modifiedAt: `2026-08-13T08:00:0${writes.length}Z`,
      };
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

describe("sftp store directory tree", () => {
  it("records a tree error with retry instead of staying stuck loading", async () => {
    let failRoot = true;
    const fixtures = setup({
      "sftp.list": (params: ListSftpDirectoryParams) => {
        fixtures.listCalls.push(params);
        if (params.path === "/" && failRoot) {
          throw { code: -32400, message: "permission denied" };
        }
        return { path: params.path, entries: [sampleSftpEntry({ name: "etc", path: "/etc", isDir: true })] };
      },
    });
    const connection = useConnectionStore();
    await connection.initialize();
    const store = useSftpStore();

    await store.openForHost("host-1");
    fixtures.host.emitEvent(
      sessionEvent(sampleSftpSession({ state: "connected", homeDirectory: "/root" })),
    );
    await flushPromises();

    // Force a fresh failed expand of `/` by clearing any prior successful cache.
    const browse = store.browseOf(SESSION_ID);
    browse.treeChildren.clear();
    browse.treeErrors.clear();
    browse.expandedPaths.clear();

    store.toggleTreeNode(SESSION_ID, "/");
    await flushPromises();

    expect(browse.treeErrors.get("/")).toContain("permission denied");
    expect(browse.treeChildren.has("/")).toBe(false);

    failRoot = false;
    await store.retryTreeNode(SESSION_ID, "/");
    await flushPromises();

    expect(browse.treeErrors.has("/")).toBe(false);
    expect(browse.treeChildren.get("/")?.map((entry) => entry.name)).toEqual(["etc"]);
  });

  it("retries first-load listing failure via refreshDirectory", async () => {
    let failHome = true;
    const fixtures = setup({
      "sftp.list": (params: ListSftpDirectoryParams) => {
        fixtures.listCalls.push(params);
        if (params.path === "/root" && failHome) {
          throw { code: -32400, message: "home unavailable" };
        }
        return {
          path: params.path === "~" || params.path === "/root" ? "/root" : params.path,
          entries: [sampleSftpEntry({ name: "bin", path: "/root/bin", isDir: true })],
        };
      },
    });
    const connection = useConnectionStore();
    await connection.initialize();
    const store = useSftpStore();

    await store.openForHost("host-1");
    fixtures.host.emitEvent(
      sessionEvent(sampleSftpSession({ state: "connected", homeDirectory: "/root" })),
    );
    await flushPromises();

    const browse = store.browseOf(SESSION_ID);
    expect(browse.currentPath).toBe("");
    expect(browse.error?.message).toContain("home unavailable");

    failHome = false;
    await store.refreshDirectory(SESSION_ID);
    await flushPromises();

    expect(browse.error).toBeNull();
    expect(browse.currentPath).toBe("/root");
    expect(browse.entries.map((entry) => entry.name)).toEqual(["bin"]);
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

  it("retries a failed download with the same endpoints and drops the old row", async () => {
    const downloads: Array<{ sessionId: string; remotePath: string; localPath: string }> = [];
    const fixtures = setup({
      "sftp.download": (params: { sessionId: string; remotePath: string; localPath: string }) => {
        downloads.push(params);
        return {
          transfer: sampleSftpTransfer({
            id: "transfer-retry",
            kind: "download",
            remotePath: params.remotePath,
            localPath: params.localPath,
            state: "running",
          }),
        };
      },
    });
    const connection = useConnectionStore();
    await connection.initialize();
    const store = useSftpStore();
    await store.ensureLoaded();
    fixtures.host.emitEvent(
      transferEvent(
        sampleSftpTransfer({
          kind: "download",
          remotePath: "/srv/a.log",
          localPath: "C:\\tmp\\a.log",
          state: "failed",
          error: "connection reset",
        }),
      ),
    );
    await flushPromises();
    const failedId = store.transfers[0]?.id;
    expect(failedId).toBeDefined();

    await store.retryTransfer(failedId!);

    expect(downloads).toEqual([
      { sessionId: SESSION_ID, remotePath: "/srv/a.log", localPath: "C:\\tmp\\a.log" },
    ]);
    expect(store.transfers.map((item) => item.id)).toEqual(["transfer-retry"]);
  });
});

describe("sftp store mutations", () => {
  async function connectedStore(extra: RpcHandlers = {}) {
    const creates: CreateSftpEntryParams[] = [];
    const renames: RenameSftpParams[] = [];
    const chmods: ChmodSftpParams[] = [];
    const deletes: DeleteSftpEntryParams[] = [];
    const fixtures = setup({
      "sftp.create": (params: CreateSftpEntryParams) => {
        creates.push(params);
        return { accepted: true };
      },
      "sftp.rename": (params: RenameSftpParams) => {
        renames.push(params);
        return { accepted: true };
      },
      "sftp.chmod": (params: ChmodSftpParams) => {
        chmods.push(params);
        return { accepted: true };
      },
      "sftp.quickDelete": (params: DeleteSftpEntryParams) => {
        deletes.push(params);
        return { accepted: true };
      },
      ...extra,
    });
    const connection = useConnectionStore();
    await connection.initialize();
    const store = useSftpStore();
    await store.openForHost("host-1");
    fixtures.host.emitEvent(
      sessionEvent(sampleSftpSession({ state: "connected", homeDirectory: "/root" })),
    );
    await flushPromises();
    return { store, creates, renames, chmods, deletes, fixtures };
  }

  it("creates a file then refreshes the directory", async () => {
    const { store, creates, fixtures } = await connectedStore();
    const listsBefore = fixtures.listCalls.length;

    expect(await store.createEntry(SESSION_ID, "/root", "notes.txt", false)).toBe(true);
    expect(creates).toEqual([
      { sessionId: SESSION_ID, directory: "/root", name: "notes.txt", isDir: false },
    ]);
    expect(fixtures.listCalls.length).toBeGreaterThan(listsBefore);
  });

  it("renames in place and follows the open editor", async () => {
    const { store, renames } = await connectedStore({
      "sftp.read": () => ({
        contentBase64: bytesToBase64(new TextEncoder().encode("hello")),
        size: 5,
        modifiedAt: "2026-08-13T07:00:00Z",
      }),
    });
    await store.openFile(SESSION_ID, sampleSftpEntry());

    expect(await store.renameEntry(SESSION_ID, "/root/app.log", "app.txt")).toBe(true);
    expect(renames).toEqual([{ sessionId: SESSION_ID, path: "/root/app.log", newName: "app.txt" }]);
    expect(store.editor?.path).toBe("/root/app.txt");
    expect(store.editor?.name).toBe("app.txt");
  });

  it("sends chmod mode bits and quick-deletes through rm", async () => {
    const { store, chmods, deletes } = await connectedStore();

    expect(await store.chmod(SESSION_ID, "/root/app.log", 0o755)).toBe(true);
    expect(chmods).toEqual([{ sessionId: SESSION_ID, path: "/root/app.log", mode: 0o755 }]);

    expect(await store.quickDelete(SESSION_ID, "/root/www")).toBe(true);
    expect(deletes).toEqual([{ sessionId: SESSION_ID, path: "/root/www" }]);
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

  it("auto-saves once, a pause after typing stops", async () => {
    vi.useFakeTimers();
    const fixtures = editorSetup();
    const store = useSftpStore();

    await store.openFile(SESSION_ID, sampleSftpEntry());
    expect(store.editor?.content).toBe("hello");
    expect(store.editor?.status).toBe("saved");

    store.updateEditorContent("hello w");
    expect(store.editor?.status).toBe("dirty");
    await vi.advanceTimersByTimeAsync(AUTO_SAVE_DELAY_MS / 2);
    // 连续输入：前一次的定时器被重置，只保存最终内容。
    store.updateEditorContent("hello world");
    await vi.advanceTimersByTimeAsync(AUTO_SAVE_DELAY_MS - 1);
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

  it("hands the last seen mtime to the daemon and adopts the new one", async () => {
    const fixtures = editorSetup();
    const store = useSftpStore();
    await store.openFile(SESSION_ID, sampleSftpEntry());

    store.updateEditorContent("changed");
    await store.saveEditor();
    expect(fixtures.writes[0]?.expectedModifiedAt).toBe("2026-08-13T07:00:00Z");
    expect(store.editor?.modifiedAt).toBe("2026-08-13T08:00:01Z");
    expect(store.editor?.size).toBe(7);

    store.updateEditorContent("changed again");
    await store.saveEditor();
    expect(fixtures.writes[1]?.expectedModifiedAt).toBe("2026-08-13T08:00:01Z");
  });

  it("refuses to overwrite a file someone else changed until forced", async () => {
    const writes: WriteSftpFileParams[] = [];
    setup({
      "sftp.read": () => ({
        contentBase64: bytesToBase64(new TextEncoder().encode("hello")),
        size: 5,
        modifiedAt: "2026-08-13T07:00:00Z",
      }),
      "sftp.write": (params: WriteSftpFileParams) => {
        writes.push(params);
        if (params.expectedModifiedAt !== undefined) {
          throw { code: -32009, message: "the file changed on the host" };
        }
        return { size: 7, modifiedAt: "2026-08-13T09:00:00Z" };
      },
    });
    const store = useSftpStore();
    await store.openFile(SESSION_ID, sampleSftpEntry());
    store.updateEditorContent("changed");

    expect(await store.saveEditor()).toBe(false);
    expect(store.editor?.status).toBe("failed");
    expect(store.editor?.errorMessage).toContain("被别人改过");
    expect(store.editor?.content).toBe("changed");

    // 「重试保存」是用户看过提示后的明确覆盖。
    expect(await store.saveEditor({ force: true })).toBe(true);
    expect(writes[1]?.expectedModifiedAt).toBeUndefined();
    expect(store.editor?.status).toBe("saved");
    expect(store.editor?.modifiedAt).toBe("2026-08-13T09:00:00Z");
  });

  it("keeps a UTF-8 BOM across the round trip", async () => {
    const fixtures = setup({
      "sftp.read": () => ({
        contentBase64: bytesToBase64(new Uint8Array([0xef, 0xbb, 0xbf, 0x68, 0x69])),
        size: 5,
        modifiedAt: null,
      }),
    });
    const store = useSftpStore();
    await store.openFile(SESSION_ID, sampleSftpEntry());
    expect(store.editor?.content).toBe("hi");

    store.updateEditorContent("hi!");
    await store.saveEditor();
    expect([...base64ToBytes(fixtures.writes[0]?.contentBase64 ?? "")]).toEqual([
      0xef, 0xbb, 0xbf, 0x68, 0x69, 0x21,
    ]);
  });

  it("refuses text that is not UTF-8 instead of silently re-encoding it", async () => {
    setup({
      "sftp.read": () => ({
        // GBK for 「中文」: not valid UTF-8, no NUL bytes.
        contentBase64: bytesToBase64(new Uint8Array([0xd6, 0xd0, 0xce, 0xc4])),
        size: 4,
        modifiedAt: null,
      }),
    });
    const store = useSftpStore();

    await store.openFile(SESSION_ID, sampleSftpEntry({ name: "readme.txt" }));

    expect(store.editor).toBeNull();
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

describe("sftp store editor concurrency", () => {
  it("awaits an in-flight save before returning and re-checks dirty", async () => {
    let finishWrite: ((value: { size: number; modifiedAt: string }) => void) | null = null;
    const writes: WriteSftpFileParams[] = [];
    setup({
      "sftp.read": () => ({
        contentBase64: bytesToBase64(new TextEncoder().encode("hello")),
        size: 5,
        modifiedAt: "2026-08-13T07:00:00Z",
      }),
      "sftp.write": (params: WriteSftpFileParams) => {
        writes.push(params);
        return new Promise<{ size: number; modifiedAt: string }>((resolve) => {
          finishWrite = resolve;
        });
      },
    });
    const store = useSftpStore();
    await store.openFile(SESSION_ID, sampleSftpEntry());
    store.updateEditorContent("changed");

    const first = store.saveEditor();
    const second = store.saveEditor();
    // The write starts immediately; the second caller must join it, not start another.
    expect(writes).toHaveLength(1);

    expect(finishWrite).not.toBeNull();
    finishWrite!({ size: 7, modifiedAt: "2026-08-13T08:00:01Z" });
    await expect(first).resolves.toBe(true);
    await expect(second).resolves.toBe(true);
    expect(writes).toHaveLength(1);
    expect(store.editor?.status).toBe("saved");
  });

  it("returns false from closeEditor when save fails", async () => {
    setup({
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

    await expect(store.closeEditor()).resolves.toBe(false);
    expect(store.editor).not.toBeNull();
  });

  it("aborts openFile when the current dirty editor cannot be closed", async () => {
    let reads = 0;
    setup({
      "sftp.read": () => {
        reads += 1;
        return {
          contentBase64: bytesToBase64(new TextEncoder().encode("hello")),
          size: 5,
          modifiedAt: null,
        };
      },
      "sftp.write": () => {
        throw { code: -32400, message: "connection lost" };
      },
    });
    const store = useSftpStore();
    await store.openFile(SESSION_ID, sampleSftpEntry());
    store.updateEditorContent("changed");

    await store.openFile(
      SESSION_ID,
      sampleSftpEntry({ name: "other.log", path: "/root/other.log" }),
    );
    expect(reads).toBe(1);
    expect(store.editor?.path).toBe("/root/app.log");
  });
});

describe("sftp store awaitTransfer timeout", () => {
  it("rejects after the timeout and does not hang", async () => {
    vi.useFakeTimers();
    const fixtures = setup();
    const connection = useConnectionStore();
    await connection.initialize();
    const store = useSftpStore();
    // Seed a running transfer without completing it.
    const transfer = sampleSftpTransfer({ state: "running" });
    fixtures.host.emitEvent(transferEvent(transfer));
    await flushPromises();

    const pending = store.awaitTransfer(transfer.id, 1_000);
    const expectation = expect(pending).rejects.toThrow(/超时/);
    await vi.advanceTimersByTimeAsync(1_000);
    await expectation;
  });
});
