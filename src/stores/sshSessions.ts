import { defineStore } from "pinia";
import { computed, reactive, ref, watch } from "vue";

import { api } from "../api/client";
import { isNotFound, toDaemonError, type DaemonError } from "../api/errors";
import type { Host, HostId, SshSessionId, SshSessionInfo, SubscriptionId } from "../api/generated";
import { base64ToBytes, bytesToBase64 } from "../utils/base64";
import { useConnectionStore } from "./connection";
import { useHostMonitorStore } from "./hostMonitor";
import { useUiStore } from "./ui";
import { useWorkspaceTabsStore } from "./workspaceTabs";

/** Raw bytes per `ssh.write` call; larger pastes are split. */
const INPUT_CHUNK_BYTES = 32 * 1024;
/** Terminal size used until the terminal component measures itself. */
export const DEFAULT_COLS = 120;
export const DEFAULT_ROWS = 30;

type DataSink = (bytes: Uint8Array) => void;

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

  const sinks = new Map<SshSessionId, DataSink>();
  /** Highest sequence number already written into each terminal. */
  const watermarks = new Map<SshSessionId, number>();
  const attaching = new Set<SshSessionId>();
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

  async function ensureSubscribed(): Promise<void> {
    if (subscriptionId.value !== null) {
      return;
    }
    const result = await api.subscribe({ topics: ["ssh"], runIds: [] });
    subscriptionId.value = result.subscriptionId;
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
        !result.items.some((session) => session.id === activeSessionId.value)
      ) {
        activeSessionId.value = result.items.at(-1)?.id ?? null;
      }
      if (activeSessionId.value === null && result.items.length > 0) {
        activeSessionId.value = result.items.at(-1)?.id ?? null;
      }
    } catch (caught) {
      error.value = toDaemonError(caught);
    }
  }

  async function ensureLoaded(): Promise<void> {
    if (loaded.value) {
      return;
    }
    await refresh();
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

  /**
   * Replays retained scrollback into the session's sink, continuing after the
   * local watermark. Live chunks are ignored while a replay runs, so output
   * order is preserved; any chunk missed in between re-triggers a replay
   * through the next sequence jump.
   */
  async function attach(sessionId: SshSessionId): Promise<void> {
    if (attaching.has(sessionId)) {
      return;
    }
    attaching.add(sessionId);
    try {
      for (;;) {
        const after = watermarks.get(sessionId) ?? 0;
        const result = await api.attachSshSession({
          sessionId,
          afterSeq: after === 0 ? null : after,
        });
        upsert(result.session);
        const sink = sinks.get(sessionId);
        for (const chunk of result.chunks) {
          if (chunk.seq <= (watermarks.get(sessionId) ?? 0)) {
            continue;
          }
          sink?.(base64ToBytes(chunk.dataBase64));
          watermarks.set(sessionId, chunk.seq);
        }
        if (!result.more) {
          break;
        }
      }
    } catch (caught) {
      error.value = toDaemonError(caught);
    } finally {
      attaching.delete(sessionId);
    }
  }

  /**
   * Connects a terminal to a session's byte stream and replays history.
   * Returns the disposer the terminal calls on unmount.
   */
  function registerSink(sessionId: SshSessionId, sink: DataSink): () => void {
    sinks.set(sessionId, sink);
    watermarks.set(sessionId, 0);
    void attach(sessionId);
    return () => {
      if (sinks.get(sessionId) === sink) {
        sinks.delete(sessionId);
        watermarks.delete(sessionId);
      }
    };
  }

  /** Sends terminal input, splitting oversized pastes into chunks. */
  async function sendInput(sessionId: SshSessionId, text: string): Promise<void> {
    const bytes = new TextEncoder().encode(text);
    try {
      for (let index = 0; index < bytes.length; index += INPUT_CHUNK_BYTES) {
        await api.writeSshSession({
          sessionId,
          dataBase64: bytesToBase64(bytes.subarray(index, index + INPUT_CHUNK_BYTES)),
        });
      }
    } catch (caught) {
      ui.reportError(toDaemonError(caught), "发送终端输入失败");
    }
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

  function dropLocal(sessionId: SshSessionId): void {
    dismissed.add(sessionId);
    sinks.delete(sessionId);
    watermarks.delete(sessionId);
    lastKnownCwds.delete(sessionId);
    monitor.forget(sessionId);
    sessions.value = sessions.value.filter((session) => session.id !== sessionId);
    workspace.forget(`ssh:${sessionId}`);
    if (activeSessionId.value === sessionId) {
      activeSessionId.value =
        activeSessions.value.at(-1)?.id ?? sessions.value.at(-1)?.id ?? null;
    }
  }

  /** Closes a session (disconnecting it when still active) and drops its tab. */
  async function close(sessionId: SshSessionId): Promise<void> {
    const snapshot = sessions.value.find((session) => session.id === sessionId);
    dropLocal(sessionId);
    try {
      await api.closeSshSession({ sessionId });
    } catch (caught) {
      const failure = toDaemonError(caught);
      if (isNotFound(failure)) {
        return;
      }
      if (snapshot !== undefined) {
        dismissed.delete(sessionId);
        upsert(snapshot);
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

  connection.addEventListener((notification) => {
    switch (notification.type) {
      case "ssh.data": {
        const chunk = notification.payload.chunk;
        const sink = sinks.get(chunk.sessionId);
        if (sink === undefined || attaching.has(chunk.sessionId)) {
          // No terminal is watching, or a replay owns the stream right now;
          // the daemon's scrollback keeps the bytes until the next attach.
          return;
        }
        const watermark = watermarks.get(chunk.sessionId) ?? 0;
        if (chunk.seq <= watermark) {
          return;
        }
        if (watermark > 0 && chunk.seq > watermark + 1) {
          void attach(chunk.sessionId);
          return;
        }
        sink(base64ToBytes(chunk.dataBase64));
        watermarks.set(chunk.sessionId, chunk.seq);
        break;
      }
      case "ssh.gap":
        void attach(notification.payload.gap.sessionId);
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
        if (loaded.value) {
          void refresh();
          for (const sessionId of sinks.keys()) {
            void attach(sessionId);
          }
        }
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
      subscriptionId.value = null;
      if (epoch === 0) {
        return;
      }
      void (async () => {
        await refresh();
        for (const sessionId of sinks.keys()) {
          void attach(sessionId);
        }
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
    attach,
    registerSink,
    sendInput,
    resize,
    noteTitle,
    cwdOf,
    close,
    activate,
  };
});
