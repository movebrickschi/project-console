import { flushPromises } from "@vue/test-utils";
import { describe, expect, it } from "vitest";

import type { AttachShellSessionParams, AttachShellSessionResult, ShellDataChunk } from "../api/generated";
import { installFakeHost, sampleShellSession } from "../test/harness";
import { bytesToBase64 } from "../utils/base64";
import { useConnectionStore } from "./connection";
import { useShellSessionsStore } from "./shellSessions";
import { useUiStore } from "./ui";

const SESSION_ID = "shell-session-1";

function chunk(seq: number, text: string): ShellDataChunk {
  return {
    sessionId: SESSION_ID,
    seq,
    dataBase64: bytesToBase64(new TextEncoder().encode(text)),
  };
}

function dataEvent(payload: ShellDataChunk) {
  return {
    subscriptionId: "sub-1",
    topic: "shell",
    occurredAt: "2026-08-13T08:00:00Z",
    type: "shell.data",
    payload: { chunk: payload },
  } as const;
}

describe("shellSessions store", () => {
  it("keeps the stream sink live when close fails with a non-NotFound error", async () => {
    const host = installFakeHost({
      "events.subscribe": () => ({ subscriptionId: "sub-1" }),
      "shell.list": () => ({ items: [sampleShellSession({ id: SESSION_ID })] }),
      "shell.attach": (_params: AttachShellSessionParams): AttachShellSessionResult => ({
        session: sampleShellSession({ id: SESSION_ID, lastSeq: 0 }),
        chunks: [],
        firstAvailableSeq: null,
        more: false,
      }),
      "shell.close": () => {
        throw { code: -32000, message: "daemon busy" };
      },
    });

    const connection = useConnectionStore();
    await connection.initialize();
    const store = useShellSessionsStore();
    await store.ensureLoaded();

    const decoder = new TextDecoder();
    let text = "";
    const dispose = store.registerSink(SESSION_ID, (bytes) => {
      text += decoder.decode(bytes, { stream: true });
    });
    await flushPromises();

    await store.close(SESSION_ID);
    await flushPromises();

    expect(store.sessions).toHaveLength(1);
    expect(store.sessions[0]?.id).toBe(SESSION_ID);
    expect(useUiStore().toasts.length).toBeGreaterThan(0);

    host.emitEvent(dataEvent(chunk(1, "still-here")));
    await flushPromises();
    expect(text).toContain("still-here");
    dispose();
  });
});
