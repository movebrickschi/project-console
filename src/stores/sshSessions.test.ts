import { flushPromises } from "@vue/test-utils";
import { describe, expect, it } from "vitest";

import type {
  AttachSshSessionParams,
  AttachSshSessionResult,
  SshDataChunk,
  WriteSshSessionParams,
} from "../api/generated";
import { installFakeHost, sampleSshSession, type FakeHost } from "../test/harness";
import { bytesToBase64 } from "../utils/base64";
import { useConnectionStore } from "./connection";
import { useUiStore } from "./ui";
import { extractCwdFromTitle, useSshSessionsStore } from "./sshSessions";

const SESSION_ID = "ssh-session-1";

function chunk(seq: number, text: string): SshDataChunk {
  return {
    sessionId: SESSION_ID,
    seq,
    dataBase64: bytesToBase64(new TextEncoder().encode(text)),
  };
}

function dataEvent(payload: SshDataChunk) {
  return {
    subscriptionId: "sub-1",
    topic: "ssh",
    occurredAt: "2026-08-13T08:00:00Z",
    type: "ssh.data",
    payload: { chunk: payload },
  } as const;
}

interface SshFixtures {
  host: FakeHost;
  attachCalls: AttachSshSessionParams[];
  writes: WriteSshSessionParams[];
  setReplay: (chunks: SshDataChunk[]) => void;
}

function setup(): SshFixtures {
  const attachCalls: AttachSshSessionParams[] = [];
  const writes: WriteSshSessionParams[] = [];
  let replay: SshDataChunk[] = [];

  const host = installFakeHost({
    "events.subscribe": () => ({ subscriptionId: "sub-1" }),
    "ssh.list": () => ({ items: [sampleSshSession({ id: SESSION_ID })] }),
    "ssh.open": () => ({ session: sampleSshSession({ id: SESSION_ID, state: "connecting" }) }),
    "ssh.write": (params: WriteSshSessionParams) => {
      writes.push(params);
      return { accepted: true };
    },
    "ssh.close": () => ({ accepted: true }),
    "ssh.attach": (params: AttachSshSessionParams) => {
      attachCalls.push(params);
      const after = params.afterSeq ?? 0;
      const chunks = replay.filter((candidate) => candidate.seq > after);
      const result: AttachSshSessionResult = {
        session: sampleSshSession({ id: SESSION_ID, lastSeq: replay.at(-1)?.seq ?? 0 }),
        chunks,
        firstAvailableSeq: replay[0]?.seq ?? null,
        more: false,
      };
      return result;
    },
  });

  return {
    host,
    attachCalls,
    writes,
    setReplay: (chunks) => {
      replay = chunks;
    },
  };
}

/** Collects everything the store wrote into the fake terminal. */
function collectSink(store: ReturnType<typeof useSshSessionsStore>): {
  received: () => string;
  dispose: () => void;
} {
  const decoder = new TextDecoder();
  let text = "";
  const dispose = store.registerSink(SESSION_ID, (bytes) => {
    text += decoder.decode(bytes, { stream: true });
  });
  return { received: () => text, dispose };
}

describe("sshSessions store", () => {
  it("replays scrollback through attach when a terminal registers", async () => {
    const fixtures = setup();
    fixtures.setReplay([chunk(1, "$ "), chunk(2, "ls\r\n")]);
    const connection = useConnectionStore();
    await connection.initialize();
    const store = useSshSessionsStore();

    const sink = collectSink(store);
    await flushPromises();

    expect(fixtures.attachCalls).toEqual([{ sessionId: SESSION_ID, afterSeq: null }]);
    expect(sink.received()).toBe("$ ls\r\n");
    sink.dispose();
  });

  it("writes live chunks in order and drops duplicates", async () => {
    const fixtures = setup();
    const connection = useConnectionStore();
    await connection.initialize();
    const store = useSshSessionsStore();
    await store.ensureLoaded();

    const sink = collectSink(store);
    await flushPromises();

    fixtures.host.emitEvent(dataEvent(chunk(1, "a")));
    fixtures.host.emitEvent(dataEvent(chunk(2, "b")));
    fixtures.host.emitEvent(dataEvent(chunk(2, "b")));
    fixtures.host.emitEvent(dataEvent(chunk(3, "c")));
    await flushPromises();

    expect(sink.received()).toBe("abc");
    sink.dispose();
  });

  it("recovers a sequence jump by re-attaching from the watermark", async () => {
    const fixtures = setup();
    const connection = useConnectionStore();
    await connection.initialize();
    const store = useSshSessionsStore();
    await store.ensureLoaded();

    const sink = collectSink(store);
    await flushPromises();

    fixtures.host.emitEvent(dataEvent(chunk(1, "a")));
    // Chunks 2 and 3 were dropped by the push pipeline; the daemon still
    // retains them in its scrollback.
    fixtures.setReplay([chunk(1, "a"), chunk(2, "b"), chunk(3, "c"), chunk(4, "d")]);
    fixtures.host.emitEvent(dataEvent(chunk(4, "d")));
    await flushPromises();

    expect(sink.received()).toBe("abcd");
    expect(fixtures.attachCalls.at(-1)).toEqual({ sessionId: SESSION_ID, afterSeq: 1 });
    sink.dispose();
  });

  it("writes chunks that arrived during a replay once it finishes", async () => {
    const fixtures = setup();
    let release: () => void = () => {};
    const gate = new Promise<void>((resolve) => {
      release = resolve;
    });
    fixtures.host.setHandlers({
      "ssh.attach": async () => {
        await gate;
        const result: AttachSshSessionResult = {
          session: sampleSshSession({ id: SESSION_ID, lastSeq: 1 }),
          chunks: [chunk(1, "a")],
          firstAvailableSeq: 1,
          more: false,
        };
        return result;
      },
    });
    const connection = useConnectionStore();
    await connection.initialize();
    const store = useSshSessionsStore();
    await store.ensureLoaded();

    const sink = collectSink(store);
    await flushPromises();

    // The session keeps talking while the replay is still in flight; those
    // bytes are the tail of the burst and must not be thrown away.
    fixtures.host.emitEvent(dataEvent(chunk(2, "b")));
    await flushPromises();
    expect(sink.received()).toBe("");

    release();
    await flushPromises();

    expect(sink.received()).toBe("ab");
    sink.dispose();
  });

  it("splits large input into bounded write calls", async () => {
    const fixtures = setup();
    const connection = useConnectionStore();
    await connection.initialize();
    const store = useSshSessionsStore();

    await store.sendInput(SESSION_ID, "x".repeat(40_000));

    expect(fixtures.writes).toHaveLength(2);
    const first = fixtures.writes[0]?.dataBase64 ?? "";
    expect(atob(first)).toHaveLength(32 * 1024);
  });

  it("sends raw bytes without UTF-8 encoding", async () => {
    const fixtures = setup();
    const connection = useConnectionStore();
    await connection.initialize();
    const store = useSshSessionsStore();

    const ok = await store.sendBytes(SESSION_ID, Uint8Array.from([0x18, 0xff, 0x00]));

    expect(ok).toBe(true);
    expect(fixtures.writes).toHaveLength(1);
    expect(atob(fixtures.writes[0]?.dataBase64 ?? "")).toBe("\x18\xff\x00");
  });

  it("closes a session and moves the active tab to the remaining one", async () => {
    setup();
    const connection = useConnectionStore();
    await connection.initialize();
    const store = useSshSessionsStore();
    await store.ensureLoaded();
    expect(store.activeSessionId).toBe(SESSION_ID);

    await store.close(SESSION_ID);

    expect(store.sessions).toHaveLength(0);
    expect(store.activeSessionId).toBeNull();
  });

  it("does not resurrect a dismissed tab from a late close event", async () => {
    const fixtures = setup();
    const connection = useConnectionStore();
    await connection.initialize();
    const store = useSshSessionsStore();
    await store.ensureLoaded();

    await store.close(SESSION_ID);
    fixtures.host.emitEvent({
      subscriptionId: "sub-1",
      topic: "ssh",
      occurredAt: "2026-08-13T08:00:00Z",
      type: "ssh.session_changed",
      payload: { session: sampleSshSession({ id: SESSION_ID, state: "closed" }) },
    });
    await flushPromises();

    expect(store.sessions).toHaveLength(0);
  });

  it("drops a tab whose session is already gone on the daemon", async () => {
    const fixtures = setup();
    fixtures.host.setHandlers({
      "ssh.close": () => {
        throw { code: -32004, message: "SSH session was not found" };
      },
    });
    const connection = useConnectionStore();
    await connection.initialize();
    const store = useSshSessionsStore();
    await store.ensureLoaded();

    await store.close(SESSION_ID);

    expect(store.sessions).toHaveLength(0);
    expect(useUiStore().toasts).toEqual([]);
  });


  it("keeps the stream sink live when close fails with a non-NotFound error", async () => {
    const fixtures = setup();
    fixtures.host.setHandlers({
      "ssh.close": () => {
        throw { code: -32000, message: "daemon busy" };
      },
    });
    const connection = useConnectionStore();
    await connection.initialize();
    const store = useSshSessionsStore();
    await store.ensureLoaded();

    store.noteTitle(SESSION_ID, "root@web: /srv/app");
    const sink = collectSink(store);
    await flushPromises();

    await store.close(SESSION_ID);
    await flushPromises();

    // Tab/session restored; cwd remembered; live bytes still flow without remount.
    expect(store.sessions).toHaveLength(1);
    expect(store.sessions[0]?.id).toBe(SESSION_ID);
    expect(store.cwdOf(SESSION_ID)).toBe("/srv/app");
    expect(useUiStore().toasts.length).toBeGreaterThan(0);

    fixtures.host.emitEvent(dataEvent(chunk(1, "still-here")));
    await flushPromises();
    expect(sink.received()).toContain("still-here");
    sink.dispose();
  });

  it("remembers the last cwd parsed out of terminal titles", async () => {
    setup();
    const store = useSshSessionsStore();

    store.noteTitle(SESSION_ID, "root@web: /var/www");
    expect(store.cwdOf(SESSION_ID)).toBe("/var/www");

    // 标题里没有路径时保持上一次的值，而不是清掉。
    store.noteTitle(SESSION_ID, "vim");
    expect(store.cwdOf(SESSION_ID)).toBe("/var/www");
  });
});

describe("extractCwdFromTitle", () => {
  it("picks the trailing path segment out of common title formats", () => {
    expect(extractCwdFromTitle("root@web: /var/www")).toBe("/var/www");
    expect(extractCwdFromTitle("root@web:~/deploy")).toBe("~/deploy");
    expect(extractCwdFromTitle("root@web:~")).toBe("~");
    expect(extractCwdFromTitle("/root")).toBe("/root");
    expect(extractCwdFromTitle("Terminal — deploy@host: /srv/app logs")).toBe("/srv/app logs");
  });

  it("returns null when the title carries no path", () => {
    expect(extractCwdFromTitle("bash")).toBeNull();
    expect(extractCwdFromTitle("vim main.rs")).toBeNull();
    expect(extractCwdFromTitle("")).toBeNull();
  });
});
