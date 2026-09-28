import { describe, expect, it } from "vitest";

import { bytesToBase64 } from "../utils/base64";
import { createSessionStream, MAX_HELD_CHUNKS, type StreamChunk } from "./sessionStream";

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
    // Let the first attach finish and the pending resync run.
    await Promise.resolve();
    await Promise.resolve();
    await Promise.resolve();

    expect(attachRounds).toBeGreaterThanOrEqual(2);
    expect(received).toContain("a");
    expect(received).toContain("b");
    expect(received).toContain("c");
    // Overflow marker must not appear: those held bytes were dropped on purpose.
    expect(received).not.toContain("!");
  });
});
