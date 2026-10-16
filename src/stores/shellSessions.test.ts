import { flushPromises } from "@vue/test-utils";
import { describe, expect, it, vi } from "vitest";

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

  it("keeps one subscription when the daemon reports dropped events", async () => {
    // events.dropped bumps the session epoch on the same daemon session. The
    // store used to re-subscribe each time, stacking duplicates so every chunk
    // arrived N times and the queue overflowed again.
    let subscribes = 0;
    let attaches = 0;
    const host = installFakeHost({
      "events.subscribe": () => {
        subscribes += 1;
        return { subscriptionId: `sub-${subscribes}` };
      },
      "shell.list": () => ({ items: [sampleShellSession({ id: SESSION_ID, lastSeq: 1 })] }),
      "shell.attach": (_params: AttachShellSessionParams): AttachShellSessionResult => {
        attaches += 1;
        return {
          session: sampleShellSession({ id: SESSION_ID, lastSeq: 1 }),
          chunks: [chunk(1, "x")],
          firstAvailableSeq: 1,
          more: false,
        };
      },
    });

    const connection = useConnectionStore();
    await connection.initialize();
    const store = useShellSessionsStore();
    await store.ensureLoaded();
    const dispose = store.registerSink(SESSION_ID, () => {});
    await flushPromises();
    const subscribesBefore = subscribes;
    const attachesBefore = attaches;

    for (let round = 0; round < 3; round += 1) {
      host.emitEvent({
        subscriptionId: "sub-1",
        topic: "events",
        occurredAt: "2026-08-13T08:00:00Z",
        type: "events.dropped",
        payload: { count: 5 },
      } as never);
      await flushPromises();
    }

    expect(subscribes).toBe(subscribesBefore);
    // Recovery still happens: the watched terminal is re-synchronized.
    expect(attaches).toBeGreaterThan(attachesBefore);
    dispose();
  });

  it("never re-selects a dismissed session when the list is reloaded", async () => {
    installFakeHost({
      "events.subscribe": () => ({ subscriptionId: "sub-1" }),
      // The daemon still lists the closed console until it is reaped.
      "shell.list": () => ({
        items: [sampleShellSession({ id: "shell-a" }), sampleShellSession({ id: "shell-b" })],
      }),
      "shell.close": () => ({}),
    });
    const connection = useConnectionStore();
    await connection.initialize();
    const store = useShellSessionsStore();
    await store.ensureLoaded();
    expect(store.activeSessionId).toBe("shell-b");

    await store.close("shell-b");
    expect(store.activeSessionId).toBe("shell-a");
    store.activeSessionId = null;
    await store.refresh();
    expect(store.sessions.map((session) => session.id)).toEqual(["shell-a"]);
    expect(store.activeSessionId).toBe("shell-a");
  });

  it("drops input to an ended console and reports a failing write once", async () => {
    const host = installFakeHost({
      "events.subscribe": () => ({ subscriptionId: "sub-1" }),
      "shell.list": () => ({
        items: [
          sampleShellSession({ id: "shell-live", state: "connected" }),
          sampleShellSession({ id: "shell-ended", state: "closed" }),
        ],
      }),
      "shell.write": () => {
        throw { code: -32000, message: "pipe closed" };
      },
    });
    await useConnectionStore().initialize();
    const store = useShellSessionsStore();
    const ui = useUiStore();
    const reportError = vi.spyOn(ui, "reportError");
    await store.ensureLoaded();

    await store.sendInput("shell-ended", "x");
    expect(host.calls.some((call) => call.method === "shell.write")).toBe(false);

    await store.sendInput("shell-live", "a");
    await store.sendInput("shell-live", "b");
    expect(host.calls.filter((call) => call.method === "shell.write")).toHaveLength(2);
    expect(reportError).toHaveBeenCalledTimes(1);
  });
});
