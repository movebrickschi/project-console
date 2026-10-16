import { defineStore } from "pinia";
import { computed, reactive, ref, watch } from "vue";

import { api } from "../api/client";
import { isNotFound, toDaemonError, type DaemonError } from "../api/errors";
import type { Host, HostId, SshSessionId, SshSessionInfo, SubscriptionId } from "../api/generated";
import { bytesToBase64 } from "../utils/base64";
import { useConnectionStore } from "./connection";
import { useHostMonitorStore } from "./hostMonitor";
import { createSessionStream, type DataSink, type SinkHooks } from "./sessionStream";
import { useUiStore } from "./ui";
import { useWorkspaceTabsStore } from "./workspaceTabs";

/** Raw bytes per `ssh.write` call; larger pastes are split. */
const INPUT_CHUNK_BYTES = 32 * 1024;
/** Terminal size used until the terminal component measures itself. */
export const DEFAULT_COLS = 120;
export const DEFAULT_ROWS = 30;

function isActive(session: SshSessionInfo): boolean {
  return session.state === "connecting" || session.state === "connected";
}

/**
 * 从终端标题里启发式提取当前工作目录。
 *
 * 常见 shell 会把标题设成 `user@host: /path` 或 `user@host:~/dir`，这里取
 * 标题中最后一个以 `/` 或 `~` 开头、由冒号或空白引出的尾段。标题不带路径
 * （如 `bash`、`vim`）时返回 null——解析不出来是正常情况，调用方静默回退。
 */
export function extractCwdFromTitle(title: string): string | null {
  const match = /(?:^|[:\s])((?:~|\/)[^\r\n]*?)\s*$/.exec(title);
  return match?.[1] ?? null;
}

/**
 * Daemon-owned SSH sessions and their terminal byte streams.
 *
 * Terminals register a sink per session; ordered delivery is enforced with a
 * per-session sequence watermark. Missed chunks (dropped notifications or a
 * GUI restart) are replayed from the daemon's scrollback via `ssh.attach`.
 */
export const useSshSessionsStore = defineStore("sshSessions", () => {
  const ui = useUiStore();
  const connection = useConnectionStore();
  const workspace = useWorkspaceTabsStore();
  const monitor = useHostMonitorStore();

  const sessions = ref<SshSessionInfo[]>([]);
  const activeSessionId = ref<SshSessionId | null>(null);
  const loaded = ref(false);
  const error = ref<DaemonError | null>(null);
  const subscriptionId = ref<SubscriptionId | null>(null);

  /** 由终端标题启发式得到的每会话最近工作目录（供「文件管理」入口用）。 */
  const lastKnownCwds = reactive(new Map<SshSessionId, string>());
  /** Tabs the user already dismissed; late close events must not resurrect them. */
  const dismissed = new Set<SshSessionId>();

  const activeSessions = computed(() => sessions.value.filter(isActive));
  const activeSession = computed(
    () => sessions.value.find((session) => session.id === activeSessionId.value) ?? null,
  );

  function upsert(session: SshSessionInfo): void {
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

  const stream = createSessionStream<SshSessionInfo>({
    fetchPage: (sessionId, afterSeq) => api.attachSshSession({ sessionId, afterSeq }),
    applySession: upsert,
    reportError: (caught) => {
      error.value = toDaemonError(caught);
    },
  });

  /** Single-flight so concurrent open/refresh share one subscribe RPC. */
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
      const result = await api.subscribe({ topics: ["ssh"], runIds: [] });
      subscriptionId.value = result.subscriptionId;
      subscribedEpoch = epoch;
    })();
    try {
      await subscribeFlight;
    } finally {
      subscribeFlight = null;
    }
  }

  /** Reloads the authoritative session list from the daemon. */
  async function refresh(): Promise<void> {
    try {
      await ensureSubscribed();
      const result = await api.listSshSessions();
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

  /**
   * 唯一一处 `ssh.open` 调用：主机页的「连接」、标签页的「复制」与「连接」
   * 都走这里，省得每个入口各自拼一套参数。
   */
  async function openForHost(hostId: HostId): Promise<SshSessionInfo> {
    await ensureSubscribed();
    const result = await api.openSshSession({
      hostId,
      cols: DEFAULT_COLS,
      rows: DEFAULT_ROWS,
    });
    upsert(result.session);
    activeSessionId.value = result.session.id;
    loaded.value = true;
    workspace.select(`ssh:${result.session.id}`);
    return result.session;
  }

  /** Opens a session for a host and makes it the active tab. */
  async function open(host: Host): Promise<SshSessionInfo> {
    return openForHost(host.id);
  }

  /** Writes raw bytes to the PTY, splitting oversized payloads into chunks. */
  /** Sessions whose last write failed; the next failure stays quiet. */
  const inputFailed = new Set<SshSessionId>();

  async function sendBytes(sessionId: SshSessionId, bytes: Uint8Array): Promise<boolean> {
    const state = sessions.value.find((session) => session.id === sessionId)?.state;
    if (state === "closed" || state === "failed") {
      // The pane already says the session ended. Keystrokes, and the replies
      // xterm generates on its own (focus, cursor reports), used to raise one
      // error toast each.
      return false;
    }
    try {
      for (let index = 0; index < bytes.length; index += INPUT_CHUNK_BYTES) {
        await api.writeSshSession({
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

  /** Sends terminal input, splitting oversized pastes into chunks. */
  async function sendInput(sessionId: SshSessionId, text: string): Promise<void> {
    await sendBytes(sessionId, new TextEncoder().encode(text));
  }

  async function resize(sessionId: SshSessionId, cols: number, rows: number): Promise<void> {
    try {
      await api.resizeSshSession({ sessionId, cols, rows });
    } catch {
      // A session that just ended rejects the resize; the state event follows.
    }
  }

  /** 终端组件把每次标题变化交进来；解析不出路径就保持上一次的值。 */
  function noteTitle(sessionId: SshSessionId, title: string): void {
    const cwd = extractCwdFromTitle(title);
    if (cwd !== null) {
      lastKnownCwds.set(sessionId, cwd);
    }
  }

  /** 该会话最近一次已知的远端工作目录；未知时为 null（回退 home）。 */
  function cwdOf(sessionId: SshSessionId): string | null {
    return lastKnownCwds.get(sessionId) ?? null;
  }

  function dropLocal(sessionId: SshSessionId, options?: { keepStream?: boolean }): void {
    dismissed.add(sessionId);
    if (options?.keepStream !== true) {
      stream.forget(sessionId);
      lastKnownCwds.delete(sessionId);
      monitor.forget(sessionId);
    }
    sessions.value = sessions.value.filter((session) => session.id !== sessionId);
    workspace.forget(`ssh:${sessionId}`);
    if (activeSessionId.value === sessionId) {
      activeSessionId.value =
        activeSessions.value.at(-1)?.id ?? sessions.value.at(-1)?.id ?? null;
    }
  }

  function forgetStreamExtras(sessionId: SshSessionId): void {
    stream.forget(sessionId);
    lastKnownCwds.delete(sessionId);
    monitor.forget(sessionId);
  }

  /** Closes a session (disconnecting it when still active) and drops its tab. */
  async function close(sessionId: SshSessionId): Promise<void> {
    const snapshot = sessions.value.find((session) => session.id === sessionId);
    const wasSelected = workspace.isSelected(`ssh:${sessionId}`);
    const previousActive = activeSessionId.value;
    const cwdSnapshot = lastKnownCwds.get(sessionId);
    // Keep the stream sink/watermark until the RPC confirms close. On failure
    // the terminal component may still be mounted (or remount with the same
    // sink registration in tests); forgetting early leaves it permanently deaf.
    dropLocal(sessionId, { keepStream: true });
    try {
      await api.closeSshSession({ sessionId });
      forgetStreamExtras(sessionId);
    } catch (caught) {
      const failure = toDaemonError(caught);
      if (isNotFound(failure)) {
        forgetStreamExtras(sessionId);
        return;
      }
      if (snapshot !== undefined) {
        dismissed.delete(sessionId);
        upsert(snapshot);
        if (cwdSnapshot !== undefined) {
          lastKnownCwds.set(sessionId, cwdSnapshot);
        }
        activeSessionId.value = previousActive === sessionId ? sessionId : previousActive;
        if (wasSelected) {
          workspace.select(`ssh:${sessionId}`);
        }
        void stream.attach(sessionId);
      }
      ui.reportError(failure, "关闭 SSH 会话失败");
    }
  }

  /**
   * 用同一台主机再开一个会话，原会话原封不动。
   *
   * 同一台机器上同时开两个 shell 是常态（一个跑命令、一个看日志），
   * 从标签直接复制比回主机页再点一次「连接」少两步。
   */
  async function duplicate(sessionId: SshSessionId): Promise<SshSessionInfo | null> {
    const source = sessions.value.find((session) => session.id === sessionId);
    if (source === undefined) {
      return null;
    }
    try {
      return await openForHost(source.hostId);
    } catch (caught) {
      ui.reportError(toDaemonError(caught), `复制会话「${source.hostName}」失败`);
      return null;
    }
  }

  /**
   * 重连一个已断开或失败的会话。
   *
   * 协议里没有「就地重连」：会话是守护进程侧的活对象，断了就不能复活，
   * 只能开一个新的。但反复重试若每次都留下旧标签，一台机器很快能堆出
   * 一排失败标签，所以新会话顶替旧标签的位置，旧会话随即关闭 —— 从用户
   * 那一侧看，就是这个标签自己重连了。
   */
  async function reconnect(sessionId: SshSessionId): Promise<SshSessionInfo | null> {
    const slot = sessions.value.findIndex((session) => session.id === sessionId);
    const stale = sessions.value[slot];
    if (stale === undefined) {
      return null;
    }
    let opened: SshSessionInfo;
    try {
      opened = await openForHost(stale.hostId);
    } catch (caught) {
      ui.reportError(toDaemonError(caught), `重新连接「${stale.hostName}」失败`);
      return null;
    }
    await close(sessionId);
    // 新会话是追加到末尾的；把它搬回旧标签的位置，标签顺序才不会跳。
    const appended = sessions.value.findIndex((session) => session.id === opened.id);
    if (appended >= 0) {
      const [moved] = sessions.value.splice(appended, 1);
      if (moved !== undefined) {
        sessions.value.splice(Math.min(slot, sessions.value.length), 0, moved);
      }
    }
    activeSessionId.value = opened.id;
    workspace.select(`ssh:${opened.id}`);
    return opened;
  }

  function activate(sessionId: SshSessionId): void {
    activeSessionId.value = sessionId;
    workspace.select(`ssh:${sessionId}`);
  }

  /** Resynchronizes every watched terminal after the event stream lost ground. */
  function reattachAll(): void {
    for (const sessionId of stream.watched()) {
      void stream.attach(sessionId);
    }
  }

  connection.addEventListener((notification) => {
    switch (notification.type) {
      case "ssh.data":
        stream.accept(notification.payload.chunk);
        break;
      case "ssh.gap":
        void stream.attach(notification.payload.gap.sessionId);
        break;
      case "ssh.session_changed": {
        const session = notification.payload.session;
        upsert(session);
        if (session.state === "failed" && session.error !== null) {
          ui.notify("error", `SSH 连接失败：${session.error}`);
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

  // A new daemon session invalidates the subscription; re-subscribe and
  // resynchronize every watched terminal from authoritative state.
  watch(
    () => connection.sessionEpoch,
    (epoch) => {
      // `events.dropped` bumps the epoch on the same daemon session, where this
      // subscription is still live; re-subscribing would stack a duplicate.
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
    openForHost,
    duplicate,
    reconnect,
    attach: stream.attach,
    registerSink: (sessionId: SshSessionId, sink: DataSink, hooks?: SinkHooks) =>
      stream.registerSink(sessionId, sink, hooks),
    sendInput,
    sendBytes,
    resize,
    noteTitle,
    cwdOf,
    close,
    activate,
  };
});
