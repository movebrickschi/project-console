import { defineStore } from "pinia";
import { computed, reactive, ref, watch } from "vue";

import { api, isDesktopHost } from "../api/client";
import { isNotFound, toDaemonError, type DaemonError } from "../api/errors";
import { pickLocalProgram } from "../api/dialog";
import { openLocalPath, prepareOpenCachePath } from "../api/localFile";
import { ErrorCode } from "../api/generated";
import type {
  HostId,
  SftpEntry,
  SftpSessionId,
  SftpSessionInfo,
  SftpTransfer,
  SubscriptionId,
} from "../api/generated";
import { base64ToBytes, bytesToBase64 } from "../utils/base64";
import { posixJoin, posixParent } from "../utils/posix";
import { decodeUtf8Text, encodeUtf8Text } from "../utils/textEncoding";
import { useConnectionStore } from "./connection";
import {
  addTextEditor,
  forgetProgramId,
  preferredTextEditor,
  setPreferredEditorId,
} from "../utils/sftpEditors";
import { useUiStore } from "./ui";
import { useWorkspaceTabsStore } from "./workspaceTabs";

/**
 * 停止输入这么久之后自动保存在线编辑内容。
 *
 * 写回的是线上机器的真实文件，太短的间隔容易把敲了一半的配置推上去；
 * 这里取一个「停下来想一想」的长度，Ctrl+S 仍然立即保存。
 */
export const AUTO_SAVE_DELAY_MS = 2_500;

/** How long `awaitTransfer` waits before treating the transfer as failed. */
export const TRANSFER_WAIT_TIMEOUT_MS = 120_000;

/** 每个 SFTP 会话的浏览状态：当前目录、条目与目录树缓存。 */
export interface SftpBrowseState {
  /** 空字符串表示还没加载过任何目录。 */
  currentPath: string;
  /** 树里点中的路径，文件或目录。 */
  selectedPath: string;
  entries: SftpEntry[];
  loading: boolean;
  error: DaemonError | null;
  /** 目录树懒加载缓存：目录路径 → 其子条目（含文件）。 */
  treeChildren: Map<string, SftpEntry[]>;
  /** 目录树中已展开的节点路径。 */
  expandedPaths: Set<string>;
  /** 树节点懒加载失败时的短文案；有值时 UI 显示重试而非永久「加载中」。 */
  treeErrors: Map<string, string>;
}

/** 在线编辑器的保存状态徽标。 */
export type SftpEditorStatus = "saved" | "dirty" | "saving" | "failed";

export interface SftpEditorState {
  sessionId: SftpSessionId;
  path: string;
  name: string;
  content: string;
  /** 最近一次成功写回远端的内容，用于判断是否有未保存修改。 */
  savedContent: string;
  status: SftpEditorStatus;
  errorMessage: string | null;
  /**
   * 最近一次读到/写出时的远端 mtime。保存时原样交给守护进程做冲突检测：
   * 远端在编辑期间被别人改过就拒绝写入（`Conflict`），由用户决定覆盖还是放弃。
   */
  modifiedAt: string | null;
  size: number;
  /** 文件带 UTF-8 BOM 时为 true，保存时原样写回，避免静默改掉文件头。 */
  bom: boolean;
}

function transferVerb(kind: SftpTransfer["kind"]): string {
  switch (kind) {
    case "upload":
      return "上传";
    case "download":
      return "下载";
    case "packUpload":
      return "打包上传";
    case "packDownload":
      return "打包下载";
    default:
      return "传输";
  }
}

function isActive(session: SftpSessionInfo): boolean {
  return session.state === "connecting" || session.state === "connected";
}

function emptyBrowseState(): SftpBrowseState {
  return {
    currentPath: "",
    selectedPath: "",
    entries: [],
    loading: false,
    error: null,
    treeChildren: new Map(),
    expandedPaths: new Set(),
    treeErrors: new Map(),
  };
}

/**
 * Daemon 侧 SFTP 文件管理会话与其浏览/传输/编辑状态。
 *
 * 会话生命周期与事件订阅模式照抄 `sshSessions.ts`：会话属于守护进程，
 * GUI 重启后通过 `sftp.sessions` 恢复标签；状态变化与传输进度全部由
 * `sftp` 主题的事件驱动。
 */
export const useSftpStore = defineStore("sftp", () => {
  const ui = useUiStore();
  const connection = useConnectionStore();
  const workspace = useWorkspaceTabsStore();

  const sessions = ref<SftpSessionInfo[]>([]);
  const activeSessionId = ref<SftpSessionId | null>(null);
  const loaded = ref(false);
  const error = ref<DaemonError | null>(null);
  const subscriptionId = ref<SubscriptionId | null>(null);

  /** 每会话浏览状态；响应式 Map，视图直接读。 */
  const browsing = reactive(new Map<SftpSessionId, SftpBrowseState>());
  /** 会话尚在连接时暂存的初始目录（如终端的当前工作目录）。 */
  const pendingInitialPaths = new Map<SftpSessionId, string>();
  const dismissed = new Set<SftpSessionId>();
  /**
   * 终端侧栏用的文件会话。不进标签栏，也不抢工作区焦点。
   * 显式「文件管理」会从这里提升成标签。
   */
  const sidecarIds = new Set<SftpSessionId>();
  /** 用户明确打开过、应出现在顶栏的文件会话。 */
  const tabbedIds = ref(new Set<SftpSessionId>());

  const transfers = ref<SftpTransfer[]>([]);
  const editor = ref<SftpEditorState | null>(null);

  let autoSaveTimer: number | null = null;
  /** Shared in-flight save so concurrent callers await the same write. */
  let saveInFlight: Promise<boolean> | null = null;
  /** Single-flight for `events.subscribe` so concurrent opens share one RPC. */
  let subscribeFlight: Promise<void> | null = null;
  /** `connection.daemonEpoch` the current subscription was made under. */
  let subscribedEpoch = -1;
  /** Per-session directory list generation; stale responses are ignored. */
  const loadGenerations = new Map<SftpSessionId, number>();
  /** Per-path generation for tree lazy-loads (independent of list loads). */
  const treeLoadGenerations = new Map<string, number>();
  /** Sidecar retain counts from SSH file panes. */
  const sidecarRetain = new Map<SftpSessionId, number>();
  /** In-flight local-open kickoffs keyed by session+path. */
  const openLocalFlight = new Map<string, Promise<boolean>>();
  /** In-flight upload kickoffs keyed by session+remote path. */
  const uploadFlight = new Map<string, Promise<void>>();

  const activeSession = computed(
    () => sessions.value.find((session) => session.id === activeSessionId.value) ?? null,
  );
  const tabSessions = computed(() =>
    sessions.value.filter((session) => tabbedIds.value.has(session.id)),
  );
  const runningTransfers = computed(() =>
    transfers.value.filter((transfer) => transfer.state === "running"),
  );

  function isTabbed(sessionId: SftpSessionId): boolean {
    return tabbedIds.value.has(sessionId);
  }

  function markTabbed(sessionId: SftpSessionId): void {
    sidecarIds.delete(sessionId);
    if (tabbedIds.value.has(sessionId)) {
      return;
    }
    const next = new Set(tabbedIds.value);
    next.add(sessionId);
    tabbedIds.value = next;
  }

  function markSidecar(sessionId: SftpSessionId): void {
    if (tabbedIds.value.has(sessionId)) {
      return;
    }
    sidecarIds.add(sessionId);
  }

  function browseOf(sessionId: SftpSessionId): SftpBrowseState {
    let state = browsing.get(sessionId);
    if (state === undefined) {
      state = emptyBrowseState();
      browsing.set(sessionId, state);
    }
    // Hot-reload / older in-memory snapshots may predate treeErrors.
    if (!("treeErrors" in state) || state.treeErrors === undefined) {
      state.treeErrors = new Map();
    }
    return state;
  }

  function upsert(session: SftpSessionInfo): void {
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
    if (subscribeFlight !== null) {
      await subscribeFlight;
      return;
    }
    subscribeFlight = (async () => {
      const epoch = connection.daemonEpoch;
      const result = await api.subscribe({ topics: ["sftp"], runIds: [] });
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
      const result = await api.listSftpSessions();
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
      // 恢复的已连接会话还没有目录内容时，补一次 home 加载。
      for (const session of result.items) {
        if (dismissed.has(session.id) || sidecarIds.has(session.id)) {
          continue;
        }
        markTabbed(session.id);
        if (session.state === "connected" && browseOf(session.id).currentPath === "") {
          void loadDirectory(session.id, session.homeDirectory ?? "~");
        }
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
   * 打开（或聚焦）某台主机的文件管理会话。
   *
   * 同一主机已有活跃会话时直接切换过去，避免为同一台机器堆出一排标签；
   * `initialPath` 是希望落到的初始目录（如终端 cwd，可能带 `~`），会话
   * 连上后再解析加载，解析失败静默回退 home。
   *
   * `activate: false` 只给终端侧栏用：建会话但不进顶栏、不抢焦点。
   */
  function sessionForHost(hostId: HostId): SftpSessionInfo | null {
    return sessions.value.find((session) => session.hostId === hostId && isActive(session)) ?? null;
  }

  function shouldFollowPath(sessionId: SftpSessionId, path: string, follow?: boolean): boolean {
    if (follow === true) {
      return true;
    }
    const current = browseOf(sessionId).currentPath;
    return current === "" || current === path;
  }

  async function openForHost(
    hostId: HostId,
    initialPath?: string | null,
    options?: { activate?: boolean; force?: boolean; follow?: boolean },
  ): Promise<SftpSessionInfo> {
    const activate = options?.activate !== false;
    await ensureSubscribed();
    const existing = options?.force === true ? null : sessionForHost(hostId);
    if (existing !== null) {
      if (activate) {
        markTabbed(existing.id);
        activeSessionId.value = existing.id;
        workspace.select(`sftp:${existing.id}`);
      } else {
        markSidecar(existing.id);
        if (activeSessionId.value === null) {
          activeSessionId.value = existing.id;
        }
      }
      if (typeof initialPath === "string" && initialPath !== "") {
        if (shouldFollowPath(existing.id, initialPath, options?.follow)) {
          if (existing.state === "connected") {
            void loadDirectory(existing.id, initialPath);
          } else {
            pendingInitialPaths.set(existing.id, initialPath);
          }
        }
      }
      loaded.value = true;
      return existing;
    }

    const result = await api.openSftpSession({ hostId });
    upsert(result.session);
    if (activate) {
      markTabbed(result.session.id);
      activeSessionId.value = result.session.id;
      workspace.select(`sftp:${result.session.id}`);
    } else {
      markSidecar(result.session.id);
      if (activeSessionId.value === null) {
        activeSessionId.value = result.session.id;
      }
    }
    if (typeof initialPath === "string" && initialPath !== "") {
      pendingInitialPaths.set(result.session.id, initialPath);
    }
    loaded.value = true;
    return result.session;
  }

  function activate(sessionId: SftpSessionId): void {
    markTabbed(sessionId);
    activeSessionId.value = sessionId;
    workspace.select(`sftp:${sessionId}`);
  }

  function dropLocal(sessionId: SftpSessionId): void {
    dismissed.add(sessionId);
    sidecarIds.delete(sessionId);
    sidecarRetain.delete(sessionId);
    loadGenerations.delete(sessionId);
    for (const key of [...treeLoadGenerations.keys()]) {
      if (key.startsWith(`${sessionId}\0`)) {
        treeLoadGenerations.delete(key);
      }
    }
    if (tabbedIds.value.has(sessionId)) {
      const next = new Set(tabbedIds.value);
      next.delete(sessionId);
      tabbedIds.value = next;
    }
    browsing.delete(sessionId);
    pendingInitialPaths.delete(sessionId);
    if (editor.value?.sessionId === sessionId) {
      // 会话已经关掉，内容再也写不回去，只能放弃编辑态。
      discardEditor();
    }
    sessions.value = sessions.value.filter((session) => session.id !== sessionId);
    workspace.forget(`sftp:${sessionId}`);
    if (activeSessionId.value === sessionId) {
      activeSessionId.value = tabSessions.value.at(-1)?.id ?? sessions.value.at(-1)?.id ?? null;
    }
  }

  function retainSidecar(sessionId: SftpSessionId): void {
    sidecarRetain.set(sessionId, (sidecarRetain.get(sessionId) ?? 0) + 1);
  }

  async function releaseSidecar(sessionId: SftpSessionId): Promise<void> {
    const current = sidecarRetain.get(sessionId) ?? 0;
    if (current <= 1) {
      sidecarRetain.delete(sessionId);
    } else {
      sidecarRetain.set(sessionId, current - 1);
      return;
    }
    if (sidecarIds.has(sessionId) && !tabbedIds.value.has(sessionId)) {
      await close(sessionId);
    }
  }

  function cloneBrowse(state: SftpBrowseState): SftpBrowseState {
    return {
      currentPath: state.currentPath,
      selectedPath: state.selectedPath,
      entries: [...state.entries],
      loading: state.loading,
      error: state.error,
      treeChildren: new Map(state.treeChildren),
      expandedPaths: new Set(state.expandedPaths),
      treeErrors: new Map(state.treeErrors),
    };
  }

  function rememberedPath(sessionId: SftpSessionId): string | null {
    const current = browsing.get(sessionId)?.currentPath;
    if (typeof current === "string" && current !== "") {
      return current;
    }
    return pendingInitialPaths.get(sessionId) ?? null;
  }

  /**
   * 再开一个同主机文件会话。主机列表点开会复用活着的标签；
   * 从标签上「复制」是明确要第二扇窗口，所以这里强制新建。
   */
  async function duplicate(sessionId: SftpSessionId): Promise<SftpSessionInfo | null> {
    const source = sessions.value.find((session) => session.id === sessionId);
    if (source === undefined) {
      return null;
    }
    try {
      return await openForHost(source.hostId, rememberedPath(sessionId), { force: true });
    } catch (caught) {
      ui.reportError(toDaemonError(caught), `复制文件会话「${source.hostName}」失败`);
      return null;
    }
  }

  /**
   * 重连失败或已断开的文件会话：新开会话顶替旧标签，避免堆一排失败页。
   */
  async function reconnect(sessionId: SftpSessionId): Promise<SftpSessionInfo | null> {
    const slot = sessions.value.findIndex((session) => session.id === sessionId);
    const stale = sessions.value[slot];
    if (stale === undefined) {
      return null;
    }
    let opened: SftpSessionInfo;
    try {
      opened = await openForHost(stale.hostId, rememberedPath(sessionId));
    } catch (caught) {
      ui.reportError(toDaemonError(caught), `重新连接「${stale.hostName}」失败`);
      return null;
    }
    if (opened.id !== sessionId) {
      await close(sessionId);
    }
    const appended = sessions.value.findIndex((session) => session.id === opened.id);
    if (appended >= 0 && appended !== slot) {
      const [moved] = sessions.value.splice(appended, 1);
      if (moved !== undefined) {
        sessions.value.splice(Math.min(slot, sessions.value.length), 0, moved);
      }
    }
    activeSessionId.value = opened.id;
    workspace.select(`sftp:${opened.id}`);
    return opened;
  }

  /** Closes a session (disconnecting it when still active) and drops its tab. */
  async function close(sessionId: SftpSessionId): Promise<void> {
    const snapshot = sessions.value.find((session) => session.id === sessionId);
    const wasTabbed = isTabbed(sessionId);
    const browseSnapshot = browsing.get(sessionId);
    const browseClone = browseSnapshot === undefined ? null : cloneBrowse(browseSnapshot);
    const wasSelected = workspace.isSelected(`sftp:${sessionId}`);
    const previousActive = activeSessionId.value;

    if (editor.value?.sessionId === sessionId) {
      const writable =
        snapshot !== undefined &&
        (snapshot.state === "connected" || snapshot.state === "connecting");
      if (writable) {
        const closed = await closeEditor();
        if (!closed) {
          // Keep the tab and dirty buffer; operator can discard from the editor.
          return;
        }
      }
    }

    dropLocal(sessionId);
    try {
      await api.closeSftpSession({ sessionId });
    } catch (caught) {
      const failure = toDaemonError(caught);
      if (isNotFound(failure)) {
        return;
      }
      if (snapshot !== undefined) {
        dismissed.delete(sessionId);
        upsert(snapshot);
        if (wasTabbed) {
          markTabbed(sessionId);
        } else {
          markSidecar(sessionId);
        }
        if (browseClone !== null) {
          browsing.set(sessionId, browseClone);
        }
        activeSessionId.value = previousActive === sessionId ? sessionId : previousActive;
        if (wasSelected) {
          workspace.select(`sftp:${sessionId}`);
        }
      }
      ui.reportError(failure, "关闭文件管理会话失败");
    }
  }

  /**
   * 加载目录到会话的文件列表（路径可含 `~`/相对形式，由后端解析）。
   *
   * `fallbackPath` 供启发式来源（终端标题解析出的 cwd）使用：解析失败是
   * 正常情况，静默退回给定路径而不打扰用户。
   */
  async function loadDirectory(
    sessionId: SftpSessionId,
    path: string,
    fallbackPath?: string,
  ): Promise<void> {
    const browse = browseOf(sessionId);
    const generation = (loadGenerations.get(sessionId) ?? 0) + 1;
    loadGenerations.set(sessionId, generation);
    browse.loading = true;
    // Clear a prior first-load error so retry shows the loading state.
    browse.error = null;
    try {
      const result = await api.listSftpDirectory({ sessionId, path });
      if (loadGenerations.get(sessionId) !== generation) {
        return;
      }
      browse.currentPath = result.path;
      browse.selectedPath = result.path;
      browse.entries = result.entries;
      browse.error = null;
      pendingInitialPaths.delete(sessionId);
      browse.treeChildren.set(result.path, result.entries);
      expandAncestors(sessionId, result.path);
      if (result.omitted) {
        ui.notify(
          "info",
          `目录项过多，只列出前 ${result.entries.length} 项`,
          `「${result.path}」另有 ${result.omitted} 项未显示，可在终端中用 ls 查看。`,
        );
      }
    } catch (caught) {
      if (loadGenerations.get(sessionId) !== generation) {
        return;
      }
      if (fallbackPath !== undefined && fallbackPath !== path) {
        browse.loading = false;
        return loadDirectory(sessionId, fallbackPath);
      }
      const failure = toDaemonError(caught);
      if (browse.currentPath === "") {
        // First-load failure: keep the error in-panel (no flash toast).
        // Remember the attempted path so the listing retry CTA can re-hit it
        // (session_changed already consumed pendingInitialPaths before load).
        browse.error = failure;
        pendingInitialPaths.set(sessionId, path);
      } else {
        ui.reportError(failure, `打开目录「${path}」失败`);
      }
    } finally {
      if (loadGenerations.get(sessionId) === generation) {
        browse.loading = false;
      }
    }
  }

  /** Refresh current dir; on first-load failure currentPath is empty — retry pending/home. */
  async function refreshDirectory(sessionId: SftpSessionId): Promise<void> {
    const browse = browseOf(sessionId);
    if (browse.currentPath !== "") {
      await loadDirectory(sessionId, browse.currentPath);
      return;
    }
    const session = sessions.value.find((item) => item.id === sessionId);
    const home = session?.homeDirectory ?? "~";
    const path = pendingInitialPaths.get(sessionId) ?? home;
    await loadDirectory(sessionId, path, home);
  }

  /** 返回上一级目录。 */
  async function goUp(sessionId: SftpSessionId): Promise<void> {
    const browse = browseOf(sessionId);
    if (browse.currentPath !== "" && browse.currentPath !== "/") {
      await loadDirectory(sessionId, posixParent(browse.currentPath));
    }
  }

  /** 目录树懒加载：展开节点时拉取其子目录，不影响右侧列表。 */
  async function loadTreeChildren(sessionId: SftpSessionId, path: string): Promise<void> {
    const browse = browseOf(sessionId);
    if (browse.treeChildren.has(path)) {
      return;
    }
    const key = `${sessionId}\0${path}`;
    const generation = (treeLoadGenerations.get(key) ?? 0) + 1;
    treeLoadGenerations.set(key, generation);
    try {
      const result = await api.listSftpDirectory({ sessionId, path });
      if (treeLoadGenerations.get(key) !== generation) {
        return;
      }
      browse.treeErrors.delete(path);
      browse.treeChildren.set(path, result.entries);
      browse.treeChildren.set(result.path, result.entries);
      browse.treeErrors.delete(result.path);
    } catch (caught) {
      if (treeLoadGenerations.get(key) !== generation) {
        return;
      }
      const failure = toDaemonError(caught);
      browse.treeErrors.set(path, failure.message);
      ui.reportError(failure, `加载目录「${path}」失败`);
    }
  }

  function toggleTreeNode(sessionId: SftpSessionId, path: string): void {
    const browse = browseOf(sessionId);
    if (browse.expandedPaths.has(path)) {
      browse.expandedPaths.delete(path);
      browse.treeErrors.delete(path);
      return;
    }
    browse.expandedPaths.add(path);
    browse.treeErrors.delete(path);
    void loadTreeChildren(sessionId, path);
  }

  /** 树节点加载失败后的原地重试：清掉错误态再拉一次。 */
  async function retryTreeNode(sessionId: SftpSessionId, path: string): Promise<void> {
    const browse = browseOf(sessionId);
    browse.treeErrors.delete(path);
    browse.treeChildren.delete(path);
    browse.expandedPaths.add(path);
    await loadTreeChildren(sessionId, path);
  }

  function selectPath(sessionId: SftpSessionId, path: string): void {
    browseOf(sessionId).selectedPath = path;
  }

  /** 展开从根到当前目录的祖先，树才能落到文件管理器正在看的那一层。 */
  function expandAncestors(sessionId: SftpSessionId, path: string): void {
    const browse = browseOf(sessionId);
    browse.expandedPaths.add("/");
    void loadTreeChildren(sessionId, "/");
    const parts = path.split("/").filter((part) => part !== "");
    let cursor = "";
    for (const part of parts) {
      cursor = cursor === "" ? `/${part}` : `${cursor}/${part}`;
      browse.expandedPaths.add(cursor);
      void loadTreeChildren(sessionId, cursor);
    }
  }

  function upsertTransfer(transfer: SftpTransfer): void {
    const index = transfers.value.findIndex((existing) => existing.id === transfer.id);
    if (index >= 0) {
      transfers.value.splice(index, 1, transfer);
    } else {
      transfers.value.push(transfer);
    }
  }

  /** 上传一个本地文件到会话的当前目录（remotePath 由调用方拼好）。 */
  async function upload(
    sessionId: SftpSessionId,
    localPath: string,
    remotePath: string,
  ): Promise<void> {
    const key = `${sessionId}:${remotePath}`;
    const existing = uploadFlight.get(key);
    if (existing !== undefined) {
      await existing;
      return;
    }
    const flight = (async () => {
      try {
        const result = await api.uploadSftpFile({ sessionId, localPath, remotePath });
        upsertTransfer(result.transfer);
      } catch (caught) {
        ui.reportError(toDaemonError(caught), "发起上传失败");
      } finally {
        uploadFlight.delete(key);
      }
    })();
    uploadFlight.set(key, flight);
    await flight;
  }

  /** 打包上传：本地文件或目录压缩后传到 remoteDir 并在远端解压。 */
  async function packUpload(
    sessionId: SftpSessionId,
    localPath: string,
    remoteDir: string,
  ): Promise<void> {
    try {
      const result = await api.packUploadSftp({ sessionId, localPath, remoteDir });
      upsertTransfer(result.transfer);
    } catch (caught) {
      ui.reportError(toDaemonError(caught), "发起打包上传失败");
    }
  }

  /** 打包下载：远端文件或目录压缩后拉回 localDir 并解压。 */
  async function packDownload(
    sessionId: SftpSessionId,
    remotePath: string,
    localDir: string,
  ): Promise<void> {
    try {
      const result = await api.packDownloadSftp({ sessionId, remotePath, localDir });
      upsertTransfer(result.transfer);
    } catch (caught) {
      ui.reportError(toDaemonError(caught), "发起打包下载失败");
    }
  }

  /** 下载一个远端文件到本地保存位置。 */
  async function download(
    sessionId: SftpSessionId,
    remotePath: string,
    localPath: string,
  ): Promise<void> {
    try {
      const result = await api.downloadSftpFile({ sessionId, remotePath, localPath });
      upsertTransfer(result.transfer);
    } catch (caught) {
      ui.reportError(toDaemonError(caught), "发起下载失败");
    }
  }

  /** 删除文件或目录（目录递归删除），成功后刷新当前目录。 */
  async function remove(sessionId: SftpSessionId, path: string): Promise<boolean> {
    return mutateEntry(sessionId, path, () => api.deleteSftpEntry({ sessionId, path }), "删除");
  }

  /** 远端 `rm -rf`，适合大目录；根路径会被守护进程拒绝。 */
  async function quickDelete(sessionId: SftpSessionId, path: string): Promise<boolean> {
    return mutateEntry(
      sessionId,
      path,
      () => api.quickDeleteSftpEntry({ sessionId, path }),
      "快速删除",
    );
  }

  async function mutateEntry(
    sessionId: SftpSessionId,
    path: string,
    run: () => Promise<unknown>,
    verb: string,
  ): Promise<boolean> {
    try {
      await run();
    } catch (caught) {
      ui.reportError(toDaemonError(caught), `${verb}「${path}」失败`);
      return false;
    }
    if (editor.value?.sessionId === sessionId && editor.value.path === path) {
      discardEditor();
    }
    await afterMutation(sessionId, posixParent(path));
    return true;
  }

  /** 在指定目录下新建空文件或空目录。 */
  async function createEntry(
    sessionId: SftpSessionId,
    directory: string,
    name: string,
    isDir: boolean,
  ): Promise<boolean> {
    try {
      await api.createSftpEntry({ sessionId, directory, name, isDir });
    } catch (caught) {
      ui.reportError(toDaemonError(caught), `新建「${name}」失败`);
      return false;
    }
    await afterMutation(sessionId, directory);
    return true;
  }

  /** 在同一目录内重命名。 */
  async function renameEntry(
    sessionId: SftpSessionId,
    path: string,
    newName: string,
  ): Promise<boolean> {
    try {
      await api.renameSftpEntry({ sessionId, path, newName });
    } catch (caught) {
      ui.reportError(toDaemonError(caught), `重命名「${path}」失败`);
      return false;
    }
    const nextPath = posixJoin(posixParent(path), newName);
    if (editor.value?.sessionId === sessionId && editor.value.path === path) {
      editor.value.path = nextPath;
      editor.value.name = newName;
    }
    await afterMutation(sessionId, posixParent(path));
    return true;
  }

  /** 修改 Unix 权限位。 */
  async function chmod(sessionId: SftpSessionId, path: string, mode: number): Promise<boolean> {
    try {
      await api.chmodSftpEntry({ sessionId, path, mode });
    } catch (caught) {
      ui.reportError(toDaemonError(caught), `修改「${path}」权限失败`);
      return false;
    }
    await afterMutation(sessionId, posixParent(path));
    return true;
  }

  /**
   * 把远端文件拉到本机临时目录，再用系统默认程序或指定编辑器打开。
   *
   * 只在桌面宿主里可用：下载落在守护进程本机磁盘，打开也由宿主发起。
   */
  async function openWithLocal(
    sessionId: SftpSessionId,
    entry: SftpEntry,
    programId?: string,
  ): Promise<boolean> {
    if (entry.isDir) {
      return false;
    }
    if (!isDesktopHost()) {
      ui.notify("error", "用本地程序打开需要桌面应用");
      return false;
    }
    const flightKey = `${sessionId}:${entry.path}:${programId ?? ""}`;
    const inflight = openLocalFlight.get(flightKey);
    if (inflight !== undefined) {
      return inflight;
    }
    const flight = openWithLocalBody(sessionId, entry, programId).finally(() => {
      openLocalFlight.delete(flightKey);
    });
    openLocalFlight.set(flightKey, flight);
    return flight;
  }

  async function openWithLocalBody(
    sessionId: SftpSessionId,
    entry: SftpEntry,
    programId?: string,
  ): Promise<boolean> {
    let localPath: string;
    try {
      localPath = await prepareOpenCachePath(entry.name);
    } catch (caught) {
      ui.reportError(toDaemonError(caught), "准备本地缓存失败");
      return false;
    }
    try {
      const result = await api.downloadSftpFile({
        sessionId,
        remotePath: entry.path,
        localPath,
      });
      upsertTransfer(result.transfer);
      const finished = await awaitTransfer(result.transfer.id);
      if (finished.state !== "done" && finished.state !== "cancelled") {
        ui.notify("error", `下载「${entry.name}」失败`, finished.error ?? undefined);
        return false;
      }
      if (finished.state === "cancelled") {
        ui.notify("info", `已取消下载「${entry.name}」`);
        return false;
      }
    } catch (caught) {
      ui.reportError(toDaemonError(caught), `下载「${entry.name}」失败`);
      return false;
    }
    try {
      await openLocalPath(localPath, programId);
    } catch (caught) {
      const failure = toDaemonError(caught);
      if (programId !== undefined && isUnknownProgramId(failure)) {
        forgetProgramId(programId);
        ui.notify("info", "本地编辑器已失效，请重新选择");
        const program = await pickLocalProgram();
        if (program === null) {
          return false;
        }
        const editor = addTextEditor(program.id, program.name);
        setPreferredEditorId(editor.id);
        try {
          await openLocalPath(localPath, program.id);
          return true;
        } catch (retryCaught) {
          ui.reportError(toDaemonError(retryCaught), `打开「${entry.name}」失败`);
          return false;
        }
      }
      ui.reportError(failure, `打开「${entry.name}」失败`);
      return false;
    }
    return true;
  }

  /**
   * Shared open path for double-click and the context-menu Open item:
   * preferred local editor when set, otherwise the built-in online editor.
   */
  async function openEntry(sessionId: SftpSessionId, entry: SftpEntry): Promise<void> {
    if (entry.isDir || entry.isSymlink) {
      await loadDirectory(sessionId, entry.path);
      return;
    }
    const preferred = preferredTextEditor();
    if (preferred !== null) {
      await openWithLocal(sessionId, entry, preferred.programId);
      return;
    }
    await openFile(sessionId, entry);
  }

  async function cancelTransfer(transferId: SftpTransfer["id"]): Promise<void> {
    try {
      const result = await api.cancelSftpTransfer({ transferId });
      upsertTransfer(result.transfer);
    } catch (caught) {
      ui.reportError(toDaemonError(caught), "取消传输失败");
    }
  }

  /**
   * Starts a failed or cancelled transfer again with the same endpoints. The
   * daemon has no resume, so this is a fresh transfer; the old row is dropped
   * so the list does not show both.
   */
  async function retryTransfer(transferId: SftpTransfer["id"]): Promise<void> {
    const old = transfers.value.find((item) => item.id === transferId);
    if (old === undefined || old.state === "running" || old.state === "done") {
      return;
    }
    transfers.value = transfers.value.filter((item) => item.id !== transferId);
    switch (old.kind) {
      case "upload":
        await upload(old.sessionId, old.localPath, old.remotePath);
        break;
      case "download":
        await download(old.sessionId, old.remotePath, old.localPath);
        break;
      case "packUpload":
        await packUpload(old.sessionId, old.localPath, old.remotePath);
        break;
      case "packDownload":
        await packDownload(old.sessionId, old.remotePath, old.localPath);
        break;
    }
  }

  function isUnknownProgramId(error: DaemonError): boolean {
    return /unknown program id/i.test(error.message);
  }

  function awaitTransfer(
    transferId: SftpTransfer["id"],
    timeoutMs: number = TRANSFER_WAIT_TIMEOUT_MS,
  ): Promise<SftpTransfer> {
    const current = transfers.value.find((item) => item.id === transferId);
    if (
      current?.state === "done" ||
      current?.state === "failed" ||
      current?.state === "cancelled"
    ) {
      return Promise.resolve(current);
    }
    return new Promise((resolve, reject) => {
      let settled = false;
      const finish = (action: () => void): void => {
        if (settled) {
          return;
        }
        settled = true;
        window.clearTimeout(timer);
        stop();
        action();
      };
      const stop = watch(
        transfers,
        (list) => {
          const item = list.find((entry) => entry.id === transferId);
          if (
            item?.state === "done" ||
            item?.state === "failed" ||
            item?.state === "cancelled"
          ) {
            finish(() => resolve(item));
          }
        },
        { deep: true, immediate: true },
      );
      const timer = window.setTimeout(() => {
        finish(() =>
          reject(new Error(`等待传输完成超时（${Math.round(timeoutMs / 1000)}s）`)),
        );
      }, timeoutMs);
    });
  }

  async function afterMutation(sessionId: SftpSessionId, directory: string): Promise<void> {
    const browse = browseOf(sessionId);
    browse.treeChildren.delete(directory);
    browse.treeErrors.delete(directory);
    if (browse.currentPath === directory || browse.currentPath === "") {
      await refreshDirectory(sessionId);
      return;
    }
    if (browse.expandedPaths.has(directory)) {
      await loadTreeChildren(sessionId, directory);
    }
  }

  /** 清除已结束（完成/失败）的传输记录。 */
  function clearFinishedTransfers(): void {
    transfers.value = transfers.value.filter((transfer) => transfer.state === "running");
  }

  /**
   * 在线打开一个文本文件进入编辑态。
   *
   * 超过编辑上限（守护进程报 `FileTooLarge`）、内容含 NUL 字节（二进制
   * 特征）或不是合法 UTF-8（如 GBK 编码，保存时会被改写成乱码）时拒绝进入
   * 编辑器并引导下载。
   */
  async function openFile(sessionId: SftpSessionId, entry: SftpEntry): Promise<void> {
    if (editor.value !== null) {
      const closed = await closeEditor();
      if (!closed || editor.value !== null) {
        return;
      }
    }
    try {
      const result = await api.readSftpFile({ sessionId, path: entry.path });
      const bytes = base64ToBytes(result.contentBase64);
      if (bytes.includes(0)) {
        ui.notify("error", `「${entry.name}」是二进制文件，无法在线编辑，请下载后查看`);
        return;
      }
      const decoded = decodeUtf8Text(bytes);
      if (decoded === null) {
        ui.notify(
          "error",
          `「${entry.name}」不是 UTF-8 编码，在线编辑会破坏原有编码，请下载后用本地编辑器修改`,
        );
        return;
      }
      editor.value = {
        sessionId,
        path: entry.path,
        name: entry.name,
        content: decoded.text,
        savedContent: decoded.text,
        status: "saved",
        errorMessage: null,
        modifiedAt: result.modifiedAt,
        size: result.size,
        bom: decoded.bom,
      };
    } catch (caught) {
      const failure = toDaemonError(caught);
      if (failure.code === ErrorCode.FileTooLarge) {
        ui.notify("error", `「${entry.name}」超过在线编辑上限（512 KiB），请下载后编辑`);
        return;
      }
      ui.reportError(failure, `打开「${entry.name}」失败`);
    }
  }

  function cancelAutoSave(): void {
    if (autoSaveTimer !== null) {
      window.clearTimeout(autoSaveTimer);
      autoSaveTimer = null;
    }
  }

  function scheduleAutoSave(): void {
    cancelAutoSave();
    autoSaveTimer = window.setTimeout(() => {
      autoSaveTimer = null;
      void saveEditor();
    }, AUTO_SAVE_DELAY_MS);
  }

  /** 编辑器每次输入都走这里：更新内容并重置自动保存定时器。 */
  function updateEditorContent(content: string): void {
    const state = editor.value;
    if (state === null) {
      return;
    }
    state.content = content;
    if (content === state.savedContent) {
      // 改回了已保存的样子，无需再写一次。
      if (state.status === "dirty") {
        state.status = "saved";
      }
      cancelAutoSave();
      return;
    }
    if (state.status !== "saving") {
      state.status = "dirty";
    }
    scheduleAutoSave();
  }

  /**
   * 立即写回远端（Ctrl+S 或防抖到期）。返回是否成功。
   *
   * 默认带上打开/上次保存时的 mtime，远端文件在此期间被别人改过会以
   * `Conflict` 拒绝；`force` 用于用户看过提示后明确选择覆盖。
   */
  async function saveEditor(options: { force?: boolean } = {}): Promise<boolean> {
    if (saveInFlight !== null) {
      const ok = await saveInFlight;
      const state = editor.value;
      if (state === null) {
        return ok;
      }
      if (state.content !== state.savedContent) {
        return saveEditor(options);
      }
      return state.status !== "failed" && ok;
    }

    const state = editor.value;
    if (state === null) {
      return true;
    }
    if (state.content === state.savedContent) {
      if (state.status === "dirty") {
        state.status = "saved";
      }
      return true;
    }

    cancelAutoSave();
    const snapshot = state.content;
    state.status = "saving";
    state.errorMessage = null;

    saveInFlight = (async (): Promise<boolean> => {
      try {
        const expected = options.force ? null : state.modifiedAt;
        const result = await api.writeSftpFile({
          sessionId: state.sessionId,
          path: state.path,
          contentBase64: bytesToBase64(encodeUtf8Text(snapshot, state.bom)),
          ...(expected === null ? {} : { expectedModifiedAt: expected }),
        });
        if (editor.value === state) {
          state.modifiedAt = result.modifiedAt;
          state.size = result.size;
        }
      } catch (caught) {
        const failure = toDaemonError(caught);
        if (editor.value === state) {
          state.status = "failed";
          state.errorMessage =
            failure.code === ErrorCode.Conflict
              ? "服务器上的文件在你编辑期间被别人改过，本次未保存。「重试保存」会用当前内容覆盖服务器版本；「放弃修改」后重新打开可查看最新内容。"
              : failure.message;
        }
        return false;
      } finally {
        saveInFlight = null;
      }
      if (editor.value !== state) {
        return true;
      }
      state.savedContent = snapshot;
      if (state.content === snapshot) {
        state.status = "saved";
      } else {
        state.status = "dirty";
        scheduleAutoSave();
      }
      return true;
    })();

    return saveInFlight;
  }

  /** Close the editor; save dirty content first and return false on failure. */
  async function closeEditor(): Promise<boolean> {
    const state = editor.value;
    if (state === null) {
      return true;
    }
    if (state.content !== state.savedContent || state.status === "saving") {
      const saved = await saveEditor();
      if (!saved) {
        ui.notify("error", "自动保存失败，已保留编辑内容；可重试或选择放弃修改");
        return false;
      }
      if (editor.value !== null && editor.value.content !== editor.value.savedContent) {
        return false;
      }
    }
    discardEditor();
    return true;
  }

  function discardEditor(): void {
    cancelAutoSave();
    editor.value = null;
  }

  connection.addEventListener((notification) => {
    switch (notification.type) {
      case "sftp.session_changed": {
        const session = notification.payload.session;
        const previous = sessions.value.find((existing) => existing.id === session.id);
        upsert(session);
        if (session.state === "connected" && previous?.state !== "connected") {
          const home = session.homeDirectory ?? "~";
          const initial = pendingInitialPaths.get(session.id) ?? home;
          pendingInitialPaths.delete(session.id);
          if (browseOf(session.id).currentPath === "") {
            void loadDirectory(session.id, initial, home);
          }
        }
        if (session.state === "failed" && session.error !== null) {
          ui.notify("error", `文件管理连接失败：${session.error}`);
        }
        break;
      }
      case "sftp.transfer_changed": {
        const transfer = notification.payload.transfer;
        const known = transfers.value.find((existing) => existing.id === transfer.id);
        upsertTransfer(transfer);
        if (known?.state === transfer.state && transfer.state === "running") {
          break;
        }
        if (transfer.state === "done") {
          ui.notify("success", `「${transfer.fileName}」${transferVerb(transfer.kind)}完成`);
          // 上传落进正在浏览的目录时，让新文件立刻出现在列表里。
          const browse = browsing.get(transfer.sessionId);
          if (
            (transfer.kind === "upload" || transfer.kind === "packUpload") &&
            browse !== undefined &&
            (posixParent(transfer.remotePath) === browse.currentPath ||
              transfer.remotePath === browse.currentPath)
          ) {
            void refreshDirectory(transfer.sessionId);
          }
        } else if (transfer.state === "cancelled") {
          ui.notify("info", `「${transfer.fileName}」${transferVerb(transfer.kind)}已取消`);
        } else if (transfer.state === "failed") {
          ui.notify(
            "error",
            `「${transfer.fileName}」${transferVerb(transfer.kind)}失败`,
            transfer.error ?? undefined,
          );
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
  // reload authoritative state.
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
      void refresh();
    },
  );

  return {
    sessions,
    tabSessions,
    activeSessionId,
    activeSession,
    loaded,
    error,
    browsing,
    transfers,
    runningTransfers,
    editor,
    ensureLoaded,
    refresh,
    openForHost,
    sessionForHost,
    isTabbed,
    activate,
    duplicate,
    reconnect,
    close,
    browseOf,
    loadDirectory,
    refreshDirectory,
    goUp,
    loadTreeChildren,
    toggleTreeNode,
    retryTreeNode,
    selectPath,
    upload,
    packUpload,
    download,
    packDownload,
    remove,
    quickDelete,
    createEntry,
    renameEntry,
    chmod,
    openWithLocal,
    openEntry,
    cancelTransfer,
    retryTransfer,
    retainSidecar,
    releaseSidecar,
    clearFinishedTransfers,
    awaitTransfer,
    openFile,
    updateEditorContent,
    saveEditor,
    closeEditor,
    discardEditor,
  };
});
