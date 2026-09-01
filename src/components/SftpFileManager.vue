<script setup lang="ts">
import { computed, nextTick, ref } from "vue";

import { open as openFileDialog, save as saveFileDialog } from "@tauri-apps/plugin-dialog";

import type { SftpEntry, SftpSessionInfo } from "../api/generated";
import { useSftpStore } from "../stores/sftp";
import { useUiStore } from "../stores/ui";
import { formatBytes, formatTimestamp } from "../utils/format";
import { localBaseName, posixCrumbs, posixJoin } from "../utils/posix";
import ConfirmDialog from "./ConfirmDialog.vue";
import ContextMenu from "./ContextMenu.vue";
import SftpDirectoryTree from "./SftpDirectoryTree.vue";

/**
 * 单个 SFTP 会话的文件管理器主体：路径栏 + 目录树 + 文件列表。
 *
 * 所有远端状态都住在 sftp store 里，本组件只保留纯 UI 态（路径编辑框、
 * 右键菜单、删除确认）。
 */
const props = defineProps<{ session: SftpSessionInfo }>();

const sftp = useSftpStore();
const ui = useUiStore();

const browse = computed(() => sftp.browseOf(props.session.id));
const crumbs = computed(() => posixCrumbs(browse.value.currentPath));

/** 路径栏的编辑态：null 表示显示面包屑。 */
const pathDraft = ref<string | null>(null);
const pathInputEl = ref<HTMLInputElement | null>(null);

/** 右键菜单指向的条目；为 null 即菜单关着。 */
const menuEntryPath = ref<string | null>(null);
const menuX = ref(0);
const menuY = ref(0);
// 存路径而不是条目对象：刷新会整个替换 entries 数组，攥着旧对象菜单不会跟着变。
const menuEntry = computed(
  () => browse.value.entries.find((entry) => entry.path === menuEntryPath.value) ?? null,
);

/** 等待确认删除的条目。 */
const deleting = ref<SftpEntry | null>(null);
const deleteBusy = ref(false);

const connecting = computed(() => props.session.state === "connecting");
const failed = computed(() => props.session.state === "failed");
const closed = computed(() => props.session.state === "closed");

function typeLabel(entry: SftpEntry): string {
  if (entry.isSymlink) {
    return "链接";
  }
  if (entry.isDir) {
    return "目录";
  }
  const dot = entry.name.lastIndexOf(".");
  if (dot > 0 && dot < entry.name.length - 1) {
    return `${entry.name.slice(dot + 1).toUpperCase()} 文件`;
  }
  return "文件";
}

function beginPathEdit(): void {
  pathDraft.value = browse.value.currentPath;
  void nextTick(() => {
    pathInputEl.value?.focus();
    pathInputEl.value?.select();
  });
}

function commitPathEdit(): void {
  const draft = pathDraft.value?.trim() ?? "";
  pathDraft.value = null;
  if (draft !== "" && draft !== browse.value.currentPath) {
    void sftp.loadDirectory(props.session.id, draft);
  }
}

function cancelPathEdit(): void {
  pathDraft.value = null;
}

function onRowDoubleClick(entry: SftpEntry): void {
  if (entry.isDir) {
    void sftp.loadDirectory(props.session.id, entry.path);
    return;
  }
  if (entry.isSymlink) {
    // 链接可能指向目录也可能指向文件，让后端 realpath 之后按目录试开；
    // 不是目录时 list 会失败并 toast，符合“未知目标”的语义。
    void sftp.loadDirectory(props.session.id, entry.path);
    return;
  }
  void sftp.openFile(props.session.id, entry);
}

function openMenu(entry: SftpEntry, event: MouseEvent): void {
  menuEntryPath.value = entry.path;
  menuX.value = event.clientX;
  menuY.value = event.clientY;
}

function closeMenu(): void {
  menuEntryPath.value = null;
}

function menuOpenFile(): void {
  const entry = menuEntry.value;
  if (entry !== null && !entry.isDir) {
    void sftp.openFile(props.session.id, entry);
  }
}

function menuOpenDirectory(): void {
  const entry = menuEntry.value;
  if (entry !== null) {
    void sftp.loadDirectory(props.session.id, entry.path);
  }
}

async function menuDownload(): Promise<void> {
  const entry = menuEntry.value;
  if (entry === null || entry.isDir) {
    return;
  }
  const target = await saveFileDialog({
    title: `下载「${entry.name}」到…`,
    defaultPath: entry.name,
  });
  if (typeof target === "string" && target !== "") {
    void sftp.download(props.session.id, entry.path, target);
  }
}

function menuDelete(): void {
  deleting.value = menuEntry.value;
}

async function confirmDelete(): Promise<void> {
  const entry = deleting.value;
  if (entry === null) {
    return;
  }
  deleteBusy.value = true;
  try {
    const removed = await sftp.remove(props.session.id, entry.path);
    if (removed) {
      ui.notify("success", `已删除「${entry.name}」`);
      deleting.value = null;
    }
  } finally {
    deleteBusy.value = false;
  }
}

async function packUploadFolder(): Promise<void> {
  const selection = await openFileDialog({
    title: "选择要打包上传的文件夹",
    directory: true,
  });
  if (typeof selection !== "string" || selection === "") {
    return;
  }
  void sftp.packUpload(props.session.id, selection, browse.value.currentPath);
}

async function menuPackDownload(): Promise<void> {
  const entry = menuEntry.value;
  if (entry === null) {
    return;
  }
  const target = await openFileDialog({
    title: `打包下载「${entry.name}」到…`,
    directory: true,
  });
  if (typeof target === "string" && target !== "") {
    void sftp.packDownload(props.session.id, entry.path, target);
  }
}

async function uploadFiles(): Promise<void> {
  const selection = await openFileDialog({
    title: "选择要上传的文件",
    multiple: true,
  });
  if (selection === null) {
    return;
  }
  const paths = Array.isArray(selection) ? selection : [selection];
  const directory = browse.value.currentPath;
  for (const localPath of paths) {
    void sftp.upload(props.session.id, localPath, posixJoin(directory, localBaseName(localPath)));
  }
}
</script>

<template>
  <div class="manager">
    <p v-if="connecting" class="session-notice muted" role="status">正在连接主机…</p>
    <p v-else-if="failed" class="session-notice" role="alert">
      连接失败：{{ session.error ?? "未知原因" }}
      <button type="button" class="button button--small" @click="sftp.reconnect(session.id)">
        连接
      </button>
    </p>
    <p v-else-if="closed" class="session-notice muted">
      会话已断开，关闭标签即可清理。
      <button type="button" class="button button--small" @click="sftp.reconnect(session.id)">
        连接
      </button>
    </p>

    <template v-else>
      <div class="toolbar">
        <button
          type="button"
          class="button toolbar-button"
          title="上一级目录"
          :disabled="browse.currentPath === '/' || browse.currentPath === ''"
          @click="sftp.goUp(session.id)"
        >
          上一级
        </button>

        <div class="path-bar" :title="browse.currentPath">
          <input
            v-if="pathDraft !== null"
            ref="pathInputEl"
            v-model="pathDraft"
            class="input path-input mono"
            type="text"
            aria-label="目录路径"
            @keydown.enter.prevent="commitPathEdit"
            @keydown.esc.prevent="cancelPathEdit"
            @blur="commitPathEdit"
          />
          <div v-else class="crumbs" role="navigation" aria-label="目录面包屑">
            <template v-for="(crumb, index) in crumbs" :key="crumb.path">
              <span v-if="index > 0" class="crumb-separator" aria-hidden="true">/</span>
              <button
                type="button"
                class="crumb"
                :class="{ 'crumb--current': index === crumbs.length - 1 }"
                @click="sftp.loadDirectory(session.id, crumb.path)"
              >
                {{ crumb.label }}
              </button>
            </template>
            <button type="button" class="crumb-edit" title="输入路径跳转" @click="beginPathEdit">
              编辑
            </button>
          </div>
        </div>

        <button
          type="button"
          class="button toolbar-button"
          :disabled="browse.loading"
          @click="sftp.refreshDirectory(session.id)"
        >
          刷新
        </button>
        <button type="button" class="button button--primary toolbar-button" @click="uploadFiles">
          上传
        </button>
        <button type="button" class="button toolbar-button" @click="packUploadFolder">
          打包上传
        </button>
      </div>

      <div class="body">
        <aside class="tree scroll-y" aria-label="目录树">
          <SftpDirectoryTree :session-id="session.id" path="/" label="/" :depth="0" />
        </aside>

        <section class="listing">
          <p v-if="browse.error !== null" class="session-notice" role="alert">
            打开目录失败：{{ browse.error.message }}
          </p>
          <p v-else-if="browse.loading && browse.entries.length === 0" class="session-notice muted" role="status">
            加载中…
          </p>
          <div v-else class="table-wrap scroll-y">
            <table class="files-table">
              <thead>
                <tr>
                  <th>文件名</th>
                  <th class="size-column">大小</th>
                  <th>类型</th>
                  <th>修改时间</th>
                  <th>权限</th>
                  <th>所有者</th>
                </tr>
              </thead>
              <tbody>
                <tr v-if="browse.entries.length === 0">
                  <td colspan="6" class="muted empty-row">空目录</td>
                </tr>
                <tr
                  v-for="entry in browse.entries"
                  :key="entry.path"
                  class="file-row"
                  @dblclick="onRowDoubleClick(entry)"
                  @contextmenu.prevent="openMenu(entry, $event)"
                >
                  <td class="name-cell">
                    <svg
                      class="file-icon"
                      :class="entry.isDir ? 'file-icon--dir' : 'file-icon--file'"
                      viewBox="0 0 16 16"
                      width="14"
                      height="14"
                      fill="none"
                      stroke="currentColor"
                      stroke-width="1.3"
                      aria-hidden="true"
                    >
                      <path
                        v-if="entry.isDir"
                        d="M2 5c0-.8.6-1.5 1.5-1.5h2l1.2 1.2H12c.9 0 1.5.7 1.5 1.5v5c0 .8-.6 1.5-1.5 1.5H3.5C2.6 12.7 2 12 2 11.2z"
                      />
                      <path v-else d="M4 1.75h5l3 3v9.5H4z" />
                    </svg>
                    <span class="file-name" :title="entry.path">{{ entry.name }}</span>
                    <span v-if="entry.isSymlink" class="symlink-mark muted" title="符号链接">→</span>
                  </td>
                  <td class="mono size-cell">{{ entry.isDir ? "—" : formatBytes(entry.size) }}</td>
                  <td class="muted">{{ typeLabel(entry) }}</td>
                  <td class="muted">{{ formatTimestamp(entry.modifiedAt) }}</td>
                  <td class="mono perm-cell">{{ entry.permissions }}</td>
                  <td class="muted">{{ entry.owner }}:{{ entry.group }}</td>
                </tr>
              </tbody>
            </table>
          </div>
        </section>
      </div>
    </template>

    <ContextMenu
      :open="menuEntry !== null"
      :x="menuX"
      :y="menuY"
      :label="`「${menuEntry?.name ?? ''}」的操作`"
      @close="closeMenu"
    >
      <button
        v-if="menuEntry !== null && !menuEntry.isDir"
        type="button"
        role="menuitem"
        class="menu-item"
        @click="menuOpenFile"
      >
        在线打开
      </button>
      <button
        v-if="menuEntry?.isDir === true"
        type="button"
        role="menuitem"
        class="menu-item"
        @click="menuOpenDirectory"
      >
        打开
      </button>
      <button
        v-if="menuEntry !== null && !menuEntry.isDir"
        type="button"
        role="menuitem"
        class="menu-item"
        @click="menuDownload"
      >
        下载
      </button>
      <button
        v-if="menuEntry !== null"
        type="button"
        role="menuitem"
        class="menu-item"
        @click="menuPackDownload"
      >
        打包下载
      </button>
      <div class="menu-separator" role="separator"></div>
      <button type="button" role="menuitem" class="menu-item menu-item--danger" @click="menuDelete">
        删除
      </button>
    </ContextMenu>

    <ConfirmDialog
      :open="deleting !== null"
      title="删除"
      :message="
        deleting?.isDir === true
          ? `确定删除目录「${deleting?.name ?? ''}」吗？将递归删除其中全部内容。`
          : `确定删除「${deleting?.name ?? ''}」吗？`
      "
      detail="删除发生在远程主机上，无法撤销。"
      confirm-label="删除"
      danger
      :busy="deleteBusy"
      @confirm="confirmDelete"
      @cancel="deleting = null"
    />
  </div>
</template>

<style scoped>
.manager {
  display: grid;
  grid-template-rows: auto minmax(0, 1fr);
  gap: var(--space-2);
  height: 100%;
  min-height: 0;
}

/* 会话没有正文（连接中/失败/断开）时通知独占。 */
.manager:not(:has(.body)) {
  grid-template-rows: auto;
  align-content: start;
}

.session-notice {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--space-2);
  padding: var(--space-2) var(--space-3);
  border-radius: var(--radius-sm);
  background: var(--state-error-soft);
  color: var(--state-error);
  font-size: 12px;
}

.session-notice.muted {
  background: var(--surface-sunken);
  color: var(--text-muted);
}

.toolbar {
  display: flex;
  align-items: center;
  gap: var(--space-2);
}

.toolbar-button {
  flex: none;
  white-space: nowrap;
}

.path-bar {
  flex: 1;
  min-width: 0;
}

.path-input {
  width: 100%;
  font-size: 12px;
}

.crumbs {
  display: flex;
  align-items: center;
  gap: 2px;
  min-width: 0;
  padding: var(--space-1) var(--space-2);
  overflow-x: auto;
  border: none;
  border-radius: var(--radius-sm);
  background: var(--surface-control);
  white-space: nowrap;
}

.crumb {
  flex: none;
  padding: 1px var(--space-1);
  border: none;
  border-radius: var(--radius-sm);
  background: transparent;
  color: var(--text-default);
  font-size: 12px;
  cursor: pointer;
}

.crumb:hover {
  background: var(--surface-hover);
}

.crumb--current {
  color: var(--text-strong);
  font-weight: 600;
}

.crumb-separator {
  flex: none;
  color: var(--text-muted);
  font-size: 12px;
}

.crumb-edit {
  flex: none;
  margin-left: auto;
  padding: 1px var(--space-1);
  border: none;
  background: transparent;
  color: var(--text-muted);
  font-size: 11px;
  cursor: pointer;
}

.crumb-edit:hover {
  color: var(--accent);
}

.body {
  display: grid;
  grid-template-columns: 200px minmax(0, 1fr);
  gap: var(--space-2);
  min-height: 0;
}

.tree {
  min-height: 0;
  padding: var(--space-2);
  border: none;
  border-radius: var(--radius-md);
  background: var(--surface-raised);
  box-shadow: var(--shadow-sm);
}

.listing {
  display: grid;
  min-height: 0;
  min-width: 0;
}

.table-wrap {
  min-height: 0;
  overflow: auto;
  border: none;
  border-radius: var(--radius-md);
  background: var(--surface-raised);
  box-shadow: var(--shadow-sm);
}

.files-table {
  width: 100%;
  border-collapse: collapse;
  font-size: 12px;
}

.files-table thead th {
  position: sticky;
  top: 0;
  z-index: 1;
  padding: var(--space-2) var(--space-3);
  border-bottom: 1px solid var(--line-soft);
  color: var(--text-muted);
  background: var(--surface-raised);
  font-size: 11px;
  font-weight: 600;
  text-align: left;
  white-space: nowrap;
}

.files-table td {
  padding: var(--space-1) var(--space-3);
  border-bottom: 1px solid var(--line-soft);
  vertical-align: middle;
  white-space: nowrap;
}

.files-table tbody tr:last-child td {
  border-bottom: none;
}

.file-row {
  cursor: default;
  user-select: none;
}

.file-row:hover {
  background: var(--surface-hover);
}

.empty-row {
  padding: var(--space-4);
  text-align: center;
}

.name-cell {
  display: flex;
  align-items: center;
  gap: var(--space-1);
  min-width: 0;
  max-width: 380px;
}

.file-icon {
  flex: none;
}

.file-icon--dir {
  color: var(--state-warn);
}

.file-icon--file {
  color: var(--text-muted);
}

.file-name {
  overflow: hidden;
  color: var(--text-strong);
  white-space: nowrap;
  text-overflow: ellipsis;
}

.symlink-mark {
  flex: none;
}

.size-column,
.size-cell {
  text-align: right;
}

.perm-cell {
  font-size: 11px;
}
</style>
