import { defineStore } from "pinia";
import { computed, ref, watch } from "vue";

import { api } from "../api/client";
import { isNotFound, toDaemonError, type DaemonError } from "../api/errors";
import type { ShellSessionId, ShellSessionInfo, SubscriptionId } from "../api/generated";
import { bytesToBase64 } from "../utils/base64";
import { useConnectionStore } from "./connection";
import { createSessionStream, type DataSink, type SinkHooks } from "./sessionStream";
import { DEFAULT_COLS, DEFAULT_ROWS } from "./sshSessions";
import { useUiStore } from "./ui";
import { useWorkspaceTabsStore } from "./workspaceTabs";

const INPUT_CHUNK_BYTES = 32 * 1024;

function isActive(session: ShellSessionInfo): boolean {
  return session.state === "connecting" || session.state === "connected";
}

/**
 * Daemon-owned local PTY consoles. Same seq/gap/attach contract as SSH.
 */
export const useShellSessionsStore = defineStore("shellSessions", () => {
  const ui = useUiStore();
  const connection = useConnectionStore();
  const workspace = useWorkspaceTabsStore();

  const sessions = ref<ShellSessionInfo[]>([]);
  const activeSessionId = ref<ShellSessionId | null>(null);
  const loaded = ref(false);
  const error = ref<DaemonError | null>(null);
  const subscriptionId = ref<SubscriptionId | null>(null);

  const dismissed = new Set<ShellSessionId>();

  const activeSessions = computed(() => sessions.value.filter(isActive));
  const activeSession = computed(
    () => sessions.value.find((session) => session.id === activeSessionId.value) ?? null,
  );

  function upsert(session: ShellSessionInfo): void {
    if (dismissed.has(session.id)) {
      return;
    }
    const index = sessions.value.findIndex((existing) => existing.id === session.id);
    if (index >= 0) {
      sessions.value.splice(index, 1, session);
    } else {
      sessions.value.push(session);
    }
  }

  const stream = createSessionStream<ShellSessionInfo>({
    fetchPage: (sessionId, afterSeq) => api.attachShellSession({ sessionId, afterSeq }),
    applySession: upsert,
    reportError: (caught) => {
      error.value = toDaemonError(caught);
    },
  });

  let subscribeFlight: Promise<void> | null = null;
  /** `connection.daemonEpoch` the current subscription was made under. */
  let subscribedEpoch = -1;

  async function ensureSubscribed(): Promise<void> {
    if (subscriptionId.value !== null) {
      return;
    }
    if (subscribeFlight !== null) {
      await subscribeFlight;
      return;
    }
    subscribeFlight = (async () => {
      const epoch = connection.daemonEpoch;
      const result = await api.subscribe({ topics: ["shell"], runIds: [] });
      subscriptionId.value = result.subscriptionId;
      subscribedEpoch = epoch;
    })();
    try {
      await subscribeFlight;
    } finally {
      subscribeFlight = null;
    }
  }

  async function refresh(): Promise<void> {
    try {
      await ensureSubscribed();
      const result = await api.listShellSessions();
      sessions.value = result.items.filter((session) => !dismissed.has(session.id));
      loaded.value = true;
      error.value = null;
      if (
        activeSessionId.value !== null &&
        !sessions.value.some((session) => session.id === activeSessionId.value)
      ) {
        activeSessionId.value = sessions.value.at(-1)?.id ?? null;
      }
      if (activeSessionId.value === null && sessions.value.length > 0) {
        activeSessionId.value = sessions.value.at(-1)?.id ?? null;
      }
    } catch (caught) {
      error.value = toDaemonError(caught);
    }
  }

  let loadFlight: Promise<void> | null = null;

  async function ensureLoaded(): Promise<void> {
    if (loaded.value) {
      return;
    }
    if (loadFlight !== null) {
      await loadFlight;
      return;
    }
    loadFlight = refresh().finally(() => {
      loadFlight = null;
    });
    await loadFlight;
  }

  async function open(cwd?: string | null): Promise<ShellSessionInfo> {
    await ensureSubscribed();
    const result = await api.openShellSession({
      cols: DEFAULT_COLS,
      rows: DEFAULT_ROWS,
      cwd: cwd === undefined || cwd === "" ? null : cwd,
    });
    upsert(result.session);
    activeSessionId.value = result.session.id;
    loaded.value = true;
    workspace.select(`shell:${result.session.id}`);
    return result.session;
  }

  /** Sessions whose last write failed; the next failure stays quiet. */
  const inputFailed = new Set<ShellSessionId>();

  async function sendBytes(sessionId: ShellSessionId, bytes: Uint8Array): Promise<boolean> {
    const state = sessions.value.find((session) => session.id === sessionId)?.state;
    if (state === "closed" || state === "failed") {
      // The pane already says the session ended. Keystrokes, and the replies
      // xterm generates on its own (focus, cursor reports), used to raise one
      // error toast each.
      return false;
    }
    try {
      for (let index = 0; index < bytes.length; index += INPUT_CHUNK_BYTES) {
        await api.writeShellSession({
          sessionId,
          dataBase64: bytesToBase64(bytes.subarray(index, index + INPUT_CHUNK_BYTES)),
        });
      }
      inputFailed.delete(sessionId);
      return true;
    } catch (caught) {
      if (!inputFailed.has(sessionId)) {
        inputFailed.add(sessionId);
        ui.reportError(toDaemonError(caught), "发送终端输入失败");
      }
      return false;
    }
  }

  async function sendInput(sessionId: ShellSessionId, text: string): Promise<void> {
    await sendBytes(sessionId, new TextEncoder().encode(text));
  }

  async function resize(sessionId: ShellSessionId, cols: number, rows: number): Promise<void> {
    try {
      await api.resizeShellSession({ sessionId, cols, rows });
    } catch {
      // A session that just ended rejects the resize; the state event follows.
    }
  }

  async function rename(sessionId: ShellSessionId, title: string): Promise<ShellSessionInfo | null> {
    const source = sessions.value.find((session) => session.id === sessionId);
    try {
      const result = await api.renameShellSession({ sessionId, title });
      upsert(result.session);
      return result.session;
    } catch (caught) {
      const label = source?.title ?? sessionId;
      ui.reportError(toDaemonError(caught), `重命名控制台「${label}」失败`);
      return null;
    }
  }

  function dropLocal(sessionId: ShellSessionId, options?: { keepStream?: boolean }): void {
    dismissed.add(sessionId);
    if (options?.keepStream !== true) {
      stream.forget(sessionId);
    }
    sessions.value = sessions.value.filter((session) => session.id !== sessionId);
    workspace.forget(`shell:${sessionId}`);
    if (activeSessionId.value === sessionId) {
      activeSessionId.value =
        activeSessions.value.at(-1)?.id ?? sessions.value.at(-1)?.id ?? null;
    }
  }

  /** Closes a session (disconnecting it when still active) and drops its tab. */
  async function close(sessionId: ShellSessionId): Promise<void> {
    const snapshot = sessions.value.find((session) => session.id === sessionId);
    const wasSelected = workspace.isSelected(`shell:${sessionId}`);
    const previousActive = activeSessionId.value;
    // Keep the stream sink/watermark until the RPC confirms close so a failed
    // close can re-attach without leaving the terminal deaf.
    dropLocal(sessionId, { keepStream: true });
    try {
      await api.closeShellSession({ sessionId });
      stream.forget(sessionId);
    } catch (caught) {
      const failure = toDaemonError(caught);
      if (isNotFound(failure)) {
        stream.forget(sessionId);
        return;
      }
      if (snapshot !== undefined) {
        dismissed.delete(sessionId);
        upsert(snapshot);
        activeSessionId.value = previousActive === sessionId ? sessionId : previousActive;
        if (wasSelected) {
          workspace.select(`shell:${sessionId}`);
        }
        void stream.attach(sessionId);
      }
      ui.reportError(failure, "关闭本地控制台失败");
    }
  }

  async function duplicate(sessionId: ShellSessionId): Promise<ShellSessionInfo | null> {
    const source = sessions.value.find((session) => session.id === sessionId);
    if (source === undefined) {
      return null;
    }
    try {
      return await open(source.cwd);
    } catch (caught) {
      ui.reportError(toDaemonError(caught), `复制控制台「${source.title}」失败`);
      return null;
    }
  }

  async function reconnect(sessionId: ShellSessionId): Promise<ShellSessionInfo | null> {
    const slot = sessions.value.findIndex((session) => session.id === sessionId);
    const stale = sessions.value[slot];
    if (stale === undefined) {
      return null;
    }
    let opened: ShellSessionInfo;
    try {
      opened = await open(stale.cwd);
    } catch (caught) {
      ui.reportError(toDaemonError(caught), `重新打开「${stale.title}」失败`);
      return null;
    }
    if (stale.title !== opened.title) {
      const renamed = await rename(opened.id, stale.title);
      if (renamed !== null) {
        opened = renamed;
      }
    }
    await close(sessionId);
    const appended = sessions.value.findIndex((session) => session.id === opened.id);
    if (appended >= 0) {
      const [moved] = sessions.value.splice(appended, 1);
      if (moved !== undefined) {
        sessions.value.splice(Math.min(slot, sessions.value.length), 0, moved);
      }
    }
    activeSessionId.value = opened.id;
    workspace.select(`shell:${opened.id}`);
    return opened;
  }

  function activate(sessionId: ShellSessionId): void {
    activeSessionId.value = sessionId;
    workspace.select(`shell:${sessionId}`);
  }

  /** Resynchronizes every watched terminal after the event stream lost ground. */
  function reattachAll(): void {
    for (const sessionId of stream.watched()) {
      void stream.attach(sessionId);
    }
  }

  connection.addEventListener((notification) => {
    switch (notification.type) {
      case "shell.data":
        stream.accept(notification.payload.chunk);
        break;
      case "shell.gap":
        void stream.attach(notification.payload.gap.sessionId);
        break;
      case "shell.session_changed": {
        const session = notification.payload.session;
        upsert(session);
        if (session.state === "failed" && session.error !== null) {
          ui.notify("error", `本地控制台失败：${session.error}`);
        }
        break;
      }
      case "events.dropped":
        // Recovery is owned by the sessionEpoch watcher (connection bumps it).
        break;
      default:
        break;
    }
  });

  watch(
    () => connection.sessionEpoch,
    (epoch) => {
      // `events.dropped` bumps the epoch on the same daemon session, where this
      // subscription is still live. Re-subscribing used to stack a duplicate
      // each time, so every chunk arrived N times, the queue overflowed again
      // and the next drop added another one.
      if (subscribedEpoch !== connection.daemonEpoch) {
        subscriptionId.value = null;
      }
      if (epoch === 0) {
        return;
      }
      void (async () => {
        await refresh();
        reattachAll();
      })();
    },
  );

  return {
    sessions,
    activeSessionId,
    activeSession,
    activeSessions,
    loaded,
    error,
    ensureLoaded,
    refresh,
    open,
    rename,
    duplicate,
    reconnect,
    attach: stream.attach,
    registerSink: (sessionId: ShellSessionId, sink: DataSink, hooks?: SinkHooks) =>
      stream.registerSink(sessionId, sink, hooks),
    sendInput,
    sendBytes,
    resize,
    close,
    activate,
  };
});
