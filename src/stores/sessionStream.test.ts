import { describe, expect, it, vi } from "vitest";

import { bytesToBase64 } from "../utils/base64";
import {
  ATTACH_RETRY_BASE_MS,
  createSessionStream,
  MAX_HELD_CHUNKS,
  type StreamChunk,
} from "./sessionStream";

const SESSION_ID = "sess-1";

function chunk(seq: number, text: string): StreamChunk {
  return {
    sessionId: SESSION_ID,
    seq,
    dataBase64: bytesToBase64(new TextEncoder().encode(text)),
  };
}

describe("createSessionStream", () => {
  it("resyncs after held-buffer overflow while an attach is still in flight", async () => {
    let releaseAttach: () => void = () => {};
    const gate = new Promise<void>((resolve) => {
      releaseAttach = resolve;
    });
    let attachRounds = 0;
    const fetchCalls: Array<number | null> = [];

    const stream = createSessionStream<{ id: string }>({
      fetchPage: async (_sessionId, afterSeq) => {
        attachRounds += 1;
        fetchCalls.push(afterSeq);
        // First attach stays blocked so accept() can overflow the held queue.
        if (attachRounds === 1) {
          await gate;
          return {
            session: { id: SESSION_ID },
            chunks: [chunk(1, "a")],
            more: false,
          };
        }
        // Resync round after overflow: deliver the missing tail from the daemon.
        return {
          session: { id: SESSION_ID },
          chunks: [chunk(2, "b"), chunk(3, "c")],
          more: false,
        };
      },
      applySession: () => {},
      reportError: (caught) => {
        throw caught;
      },
    });

    const decoder = new TextDecoder();
    let received = "";
    stream.registerSink(SESSION_ID, (bytes) => {
      received += decoder.decode(bytes, { stream: true });
    });

    // Flood live chunks while the first attach is still blocked. The last push
    // overflows the held buffer; without pendingResync the resync would be a
    // no-op and the terminal would permanently miss bytes.
    for (let seq = 2; seq <= MAX_HELD_CHUNKS + 2; seq += 1) {
      stream.accept(chunk(seq, seq === MAX_HELD_CHUNKS + 2 ? "!" : "."));
    }

    releaseAttach();
    await vi.waitFor(() => {
      expect(attachRounds).toBeGreaterThanOrEqual(2);
      expect(received).toContain("a");
      expect(received).toContain("b");
      expect(received).toContain("c");
    });
    // Overflow marker must not appear: those held bytes were dropped on purpose.
    expect(received).not.toContain("!");
  });
  it("replays full history for a terminal that re-registers while an attach is in flight", async () => {
    // Switching away from the console page and back remounts the terminal. If
    // a gap-triggered attach (asking for chunks after the old watermark) was
    // still running, the new terminal used to receive only that tail.
    const history = [chunk(1, "a"), chunk(2, "b"), chunk(3, "c"), chunk(4, "d")];
    let release: () => void = () => {};
    const gate = new Promise<void>((resolve) => {
      release = resolve;
    });
    const fetchCalls: Array<number | null> = [];
    const stream = createSessionStream<{ id: string }>({
      fetchPage: async (_sessionId, afterSeq) => {
        fetchCalls.push(afterSeq);
        if (fetchCalls.length === 2) {
          await gate;
        }
        return {
          session: { id: SESSION_ID },
          chunks: history.filter((item) => afterSeq === null || item.seq > afterSeq),
          more: false,
        };
      },
      applySession: () => {},
      reportError: (caught) => {
        throw caught;
      },
    });

    const decoder = new TextDecoder();
    let first = "";
    const disposeFirst = stream.registerSink(SESSION_ID, (bytes) => {
      first += decoder.decode(bytes);
    });
    await vi.waitFor(() => expect(first).toBe("abcd"));

    // A gap (seq 6 after 4) starts a round that blocks on the daemon.
    stream.accept(chunk(6, "f"));
    expect(fetchCalls).toEqual([null, 4]);

    disposeFirst();
    let second = "";
    stream.registerSink(SESSION_ID, (bytes) => {
      second += decoder.decode(bytes);
    });
    release();

    await vi.waitFor(() => expect(second).toBe("abcd"));
    expect(fetchCalls.at(-1)).toBeNull();
  });

  it("reports a failed replay and lets a later attach recover the whole history", async () => {
    let fail = true;
    let clock = 0;
    const errors: unknown[] = [];
    const stream = createSessionStream<{ id: string }>({
      now: () => clock,
      fetchPage: async () => {
        if (fail) {
          throw new Error("frame dropped");
        }
        return {
          session: { id: SESSION_ID },
          chunks: [chunk(1, "a"), chunk(2, "b"), chunk(3, "c")],
          more: false,
        };
      },
      applySession: () => {},
      reportError: (caught) => {
        errors.push(caught);
      },
    });

    const decoder = new TextDecoder();
    let received = "";
    const failed = vi.fn();
    const replayed = vi.fn();
    stream.registerSink(
      SESSION_ID,
      (bytes) => {
        received += decoder.decode(bytes);
      },
      { onFailed: failed, onReplayed: replayed },
    );
    await vi.waitFor(() => expect(failed).toHaveBeenCalledTimes(1));
    expect(errors).toHaveLength(1);
    expect(received).toBe("");

    // A live chunk must not jump the empty terminal past the history.
    fail = false;
    clock += ATTACH_RETRY_BASE_MS;
    stream.accept(chunk(3, "c"));
    await vi.waitFor(() => expect(replayed).toHaveBeenCalledWith(3));
    expect(received).toBe("abc");
  });

  it("fails a replay page that never answers so live output is not held forever", async () => {
    let hang = true;
    let clock = 0;
    const stream = createSessionStream<{ id: string }>({
      now: () => clock,
      fetchPage: (_sessionId, afterSeq) => {
        if (hang) {
          return new Promise(() => {});
        }
        return Promise.resolve({
          session: { id: SESSION_ID },
          chunks: [chunk(1, "a"), chunk(2, "b")].filter(
            (item) => afterSeq === null || item.seq > afterSeq,
          ),
          more: false,
        });
      },
      applySession: () => {},
      reportError: () => {},
      pageTimeoutMs: 20,
    });

    const decoder = new TextDecoder();
    let received = "";
    const failed = vi.fn();
    stream.registerSink(
      SESSION_ID,
      (bytes) => {
        received += decoder.decode(bytes);
      },
      { onFailed: failed },
    );
    await vi.waitFor(() => expect(failed).toHaveBeenCalledTimes(1));
    expect(String(failed.mock.calls[0]?.[0])).toContain("超时");

    // Once the daemon answers again, the next live chunk recovers everything.
    hang = false;
    clock += ATTACH_RETRY_BASE_MS;
    stream.accept(chunk(3, "c"));
    await vi.waitFor(() => expect(received).toBe("ab"));
  });

  it("backs off instead of retrying a failing replay on every live chunk", async () => {
    let clock = 0;
    let fail = true;
    const fetchPage = vi.fn(async () => {
      if (fail) {
        throw new Error("response exceeded the frame limit");
      }
      return {
        session: { id: SESSION_ID },
        chunks: [chunk(1, "a"), chunk(2, "b"), chunk(3, "c"), chunk(4, "d")],
        more: false,
      };
    });
    const reportError = vi.fn();
    const stream = createSessionStream<{ id: string }>({
      fetchPage,
      applySession: () => {},
      reportError,
      now: () => clock,
    });
    let received = "";
    const decoder = new TextDecoder();
    const failed = vi.fn();
    stream.registerSink(
      SESSION_ID,
      (bytes) => {
        received += decoder.decode(bytes);
      },
      { onFailed: failed },
    );
    await vi.waitFor(() => expect(failed).toHaveBeenCalledTimes(1));

    // A busy TUI keeps streaming; none of it may start another doomed round.
    for (let seq = 2; seq <= 40; seq += 1) {
      stream.accept(chunk(seq, "x"));
    }
    await Promise.resolve();
    expect(fetchPage).toHaveBeenCalledTimes(1);

    // After the pause one retry runs; a second failure doubles the pause and
    // does not raise another toast.
    clock += ATTACH_RETRY_BASE_MS;
    stream.accept(chunk(41, "x"));
    await vi.waitFor(() => expect(failed).toHaveBeenCalledTimes(2));
    expect(fetchPage).toHaveBeenCalledTimes(2);
    clock += ATTACH_RETRY_BASE_MS;
    stream.accept(chunk(42, "x"));
    await Promise.resolve();
    expect(fetchPage).toHaveBeenCalledTimes(2);
    expect(reportError).toHaveBeenCalledTimes(1);

    // The notice's 重试 bypasses the pause and recovers the whole history.
    fail = false;
    await stream.attach(SESSION_ID);
    expect(received).toBe("abcd");
    expect(fetchPage).toHaveBeenCalledTimes(3);
  });
});
