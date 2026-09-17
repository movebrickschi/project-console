<script setup lang="ts">
import { computed, ref } from "vue";

import { open as openFileDialog, save as saveFileDialog } from "@tauri-apps/plugin-dialog";

import { pickExecutable } from "../api/dialog";
import type { SftpEntry, SftpSessionInfo } from "../api/generated";
import { useSftpStore } from "../stores/sftp";
import { useUiStore } from "../stores/ui";
import { writeClipboard } from "../utils/clipboard";
import { localBaseName, posixJoin } from "../utils/posix";
import {
  BUILTIN_EDITOR_ID,
  addTextEditor,
  listTextEditors,
  preferredEditorId,
  setPreferredEditorId,
  type SftpTextEditor,
} from "../utils/sftpEditors";
import { validateRemoteEntryName } from "../utils/sftpEntryName";
import ConfirmDialog from "./ConfirmDialog.vue";
import ContextMenu from "./ContextMenu.vue";
import PromptDialog from "./PromptDialog.vue";
import SftpPermissionsDialog from "./SftpPermissionsDialog.vue";

/**
 * 文件列表 / 目录树共用的右键菜单。
 *
 * 文件和目录的条目不同：目录没有「打开方式」「选择文本编辑器」；空白处
 * 只留刷新、上传、打包上传和新建。每个动作都接到 sftp store。
 */
const props = defineProps<{
  session: SftpSessionInfo;
  open: boolean;
  x: number;
  y: number;
  /** 点在条目上时有值；点在空白处为 null。 */
  entry: SftpEntry | null;
}>();

const emit = defineEmits<{ close: [] }>();

const sftp = useSftpStore();
const ui = useUiStore();

const editors = ref<SftpTextEditor[]>(listTextEditors());
const preferredId = ref(preferredEditorId());

const browse = computed(() => sftp.browseOf(props.session.id));
const isBlank = computed(() => props.entry === null);
const isFile = computed(() => props.entry !== null && !props.entry.isDir);
const isRoot = computed(() => props.entry?.path === "/");
const targetDirectory = computed(() => {
  if (props.entry?.isDir === true) {
    return props.entry.path;
  }
  return browse.value.currentPath || "/";
});

type PromptKind = "file" | "folder" | "rename" | "editor-name";
const promptKind = ref<PromptKind | null>(null);
const promptDraft = ref("");
const promptBusy = ref(false);
const pendingEditorProgram = ref("");

const deleting = ref<SftpEntry | null>(null);
const deleteBusy = ref(false);
const quickDeleting = ref<SftpEntry | null>(null);
const permissionsEntry = ref<SftpEntry | null>(null);
const permissionsBusy = ref(false);

const promptTitle = computed(() => {
  switch (promptKind.value) {
    case "file":
      return "新建文件";
    case "folder":
      return "新建文件夹";
    case "rename":
      return "重命名";
    case "editor-name":
      return "添加文本编辑器";
    default:
      return "";
  }
});

function refreshEditors(): void {
  editors.value = listTextEditors();
  preferredId.value = preferredEditorId();
}

function closeMenu(): void {
  emit("close");
}

function menuRefresh(): void {
  void sftp.refreshDirectory(props.session.id);
}

function menuOpen(): void {
  const entry = props.entry;
  if (entry === null) {
    return;
  }
  if (entry.isDir || entry.isSymlink) {
    void sftp.loadDirectory(props.session.id, entry.path);
    return;
  }
  const preferred = editors.value.find((item) => item.id === preferredId.value);
  if (preferred !== undefined) {
    void sftp.openWithLocal(props.session.id, entry, preferred.program);
    return;
  }
  void sftp.openFile(props.session.id, entry);
}

function menuOpenBuiltin(): void {
  const entry = props.entry;
  if (entry !== null && !entry.isDir) {
    setPreferredEditorId(BUILTIN_EDITOR_ID);
    preferredId.value = BUILTIN_EDITOR_ID;
    void sftp.openFile(props.session.id, entry);
  }
}

function menuOpenDefaultApp(): void {
  const entry = props.entry;
  if (entry !== null && !entry.isDir) {
    void sftp.openWithLocal(props.session.id, entry);
  }
}

async function menuOpenWithProgram(): Promise<void> {
  const entry = props.entry;
  if (entry === null || entry.isDir) {
    return;
  }
  const program = await pickExecutable();
  if (program === null) {
    return;
  }
  void sftp.openWithLocal(props.session.id, entry, program);
}

function menuOpenEditor(editor: SftpTextEditor): void {
  setPreferredEditorId(editor.id);
  preferredId.value = editor.id;
  const entry = props.entry;
  if (entry !== null && !entry.isDir) {
    void sftp.openWithLocal(props.session.id, entry, editor.program);
  }
}

async function menuAddEditor(): Promise<void> {
  const program = await pickExecutable();
  if (program === null) {
    return;
  }
  pendingEditorProgram.value = program;
  promptDraft.value = localBaseName(program);
  promptKind.value = "editor-name";
}

async function menuCopyPath(): Promise<void> {
  const path = props.entry?.path ?? browse.value.currentPath;
  if (path === "") {
    return;
  }
  const ok = await writeClipboard(path);
  ui.notify(ok ? "success" : "error", ok ? "已复制路径" : "复制路径失败");
}

async function menuDownload(): Promise<void> {
  const entry = props.entry;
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

async function menuUpload(): Promise<void> {
  const selection = await openFileDialog({
    title: "选择要上传的文件",
    multiple: true,
  });
  if (selection === null) {
    return;
  }
  const paths = Array.isArray(selection) ? selection : [selection];
  const directory = targetDirectory.value;
  for (const localPath of paths) {
    void sftp.upload(props.session.id, localPath, posixJoin(directory, localBaseName(localPath)));
  }
}

async function menuPackUpload(): Promise<void> {
  const selection = await openFileDialog({
    title: "选择要打包上传的文件夹",
    directory: true,
  });
  if (typeof selection === "string" && selection !== "") {
    void sftp.packUpload(props.session.id, selection, targetDirectory.value);
  }
}

async function menuPackDownload(): Promise<void> {
  const entry = props.entry;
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

function beginCreate(kind: "file" | "folder"): void {
  promptDraft.value = "";
  promptKind.value = kind;
}

function beginRename(): void {
  if (props.entry === null || isRoot.value) {
    return;
  }
  promptDraft.value = props.entry.name;
  promptKind.value = "rename";
}

async function confirmPrompt(value: string): Promise<void> {
  const kind = promptKind.value;
  promptBusy.value = true;
  try {
    if (kind === "editor-name") {
      const editor = addTextEditor(pendingEditorProgram.value, value);
      refreshEditors();
      setPreferredEditorId(editor.id);
      preferredId.value = editor.id;
      const entry = props.entry;
      if (entry !== null && !entry.isDir) {
        void sftp.openWithLocal(props.session.id, entry, editor.program);
      }
      promptKind.value = null;
      return;
    }
    if (kind === "rename") {
      const entry = props.entry;
      if (entry === null) {
        return;
      }
      const renamed = await sftp.renameEntry(props.session.id, entry.path, value);
      if (renamed) {
        ui.notify("success", `已重命名为「${value}」`);
        promptKind.value = null;
      }
      return;
    }
    if (kind === "file" || kind === "folder") {
      const created = await sftp.createEntry(
        props.session.id,
        targetDirectory.value,
        value,
        kind === "folder",
      );
      if (created) {
        ui.notify("success", `已新建「${value}」`);
        promptKind.value = null;
      }
    }
  } finally {
    promptBusy.value = false;
  }
}

function menuDelete(): void {
  deleting.value = props.entry;
}

function menuQuickDelete(): void {
  quickDeleting.value = props.entry;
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

async function confirmQuickDelete(): Promise<void> {
  const entry = quickDeleting.value;
  if (entry === null) {
    return;
  }
  deleteBusy.value = true;
  try {
    const removed = await sftp.quickDelete(props.session.id, entry.path);
    if (removed) {
      ui.notify("success", `已删除「${entry.name}」`);
      quickDeleting.value = null;
    }
  } finally {
    deleteBusy.value = false;
  }
}

function menuPermissions(): void {
  permissionsEntry.value = props.entry;
}

async function confirmPermissions(mode: number): Promise<void> {
  const entry = permissionsEntry.value;
  if (entry === null) {
    return;
  }
  permissionsBusy.value = true;
  try {
    const changed = await sftp.chmod(props.session.id, entry.path, mode);
    if (changed) {
      ui.notify("success", `已修改「${entry.name}」权限`);
      permissionsEntry.value = null;
    }
  } finally {
    permissionsBusy.value = false;
  }
}
</script>

<template>
  <ContextMenu
    :open="open"
    :x="x"
    :y="y"
    :label="entry === null ? '当前目录的操作' : `「${entry.name}」的操作`"
    @close="closeMenu"
  >
    <button type="button" role="menuitem" class="menu-item" @click="menuRefresh">刷新</button>

    <button v-if="!isBlank" type="button" role="menuitem" class="menu-item" @click="menuOpen">
      打开
    </button>

    <div v-if="isFile" class="menu-submenu">
      <button type="button" role="menuitem" class="menu-item menu-item--submenu" @click.stop>
        打开方式
      </button>
      <div class="menu-submenu-panel" role="menu" aria-label="打开方式">
        <button type="button" role="menuitem" class="menu-item" @click="menuOpenBuiltin">
          在线编辑
        </button>
        <button type="button" role="menuitem" class="menu-item" @click="menuOpenDefaultApp">
          系统默认程序
        </button>
        <button type="button" role="menuitem" class="menu-item" @click="menuOpenWithProgram">
          选择程序…
        </button>
      </div>
    </div>

    <div v-if="isFile" class="menu-submenu">
      <button type="button" role="menuitem" class="menu-item menu-item--submenu" @click.stop>
        选择文本编辑器
      </button>
      <div class="menu-submenu-panel" role="menu" aria-label="选择文本编辑器">
        <button
          type="button"
          role="menuitem"
          class="menu-item"
          :class="{ 'menu-item--current': preferredId === BUILTIN_EDITOR_ID }"
          @click="menuOpenBuiltin"
        >
          内置编辑器
        </button>
        <button
          v-for="editor in editors"
          :key="editor.id"
          type="button"
          role="menuitem"
          class="menu-item"
          :class="{ 'menu-item--current': preferredId === editor.id }"
          :title="editor.program"
          @click="menuOpenEditor(editor)"
        >
          {{ editor.name }}
        </button>
        <button type="button" role="menuitem" class="menu-item" @click="menuAddEditor">
          添加编辑器…
        </button>
      </div>
    </div>

    <button v-if="!isBlank || browse.currentPath !== ''" type="button" role="menuitem" class="menu-item" @click="menuCopyPath">
      复制路径
    </button>
    <button v-if="isFile" type="button" role="menuitem" class="menu-item" @click="menuDownload">
      下载
    </button>
    <button type="button" role="menuitem" class="menu-item" @click="menuUpload">上传..</button>

    <div class="menu-submenu">
      <button type="button" role="menuitem" class="menu-item menu-item--submenu" @click.stop>
        打包传输
      </button>
      <div class="menu-submenu-panel" role="menu" aria-label="打包传输">
        <button
          v-if="!isBlank && !isRoot"
          type="button"
          role="menuitem"
          class="menu-item"
          @click="menuPackDownload"
        >
          打包下载
        </button>
        <button type="button" role="menuitem" class="menu-item" @click="menuPackUpload">
          打包上传
        </button>
      </div>
    </div>

    <div class="menu-submenu">
      <button type="button" role="menuitem" class="menu-item menu-item--submenu" @click.stop>
        新建
      </button>
      <div class="menu-submenu-panel" role="menu" aria-label="新建">
        <button type="button" role="menuitem" class="menu-item" @click="beginCreate('file')">
          文件
        </button>
        <button type="button" role="menuitem" class="menu-item" @click="beginCreate('folder')">
          文件夹
        </button>
      </div>
    </div>

    <button
      v-if="!isBlank && !isRoot"
      type="button"
      role="menuitem"
      class="menu-item"
      @click="beginRename"
    >
      重命名
    </button>
    <button
      v-if="!isBlank && !isRoot"
      type="button"
      role="menuitem"
      class="menu-item menu-item--danger"
      @click="menuDelete"
    >
      删除
    </button>
    <button
      v-if="!isBlank && !isRoot"
      type="button"
      role="menuitem"
      class="menu-item menu-item--danger"
      @click="menuQuickDelete"
    >
      快速删除(rm命令)
    </button>
    <button
      v-if="!isBlank"
      type="button"
      role="menuitem"
      class="menu-item"
      @click="menuPermissions"
    >
      文件权限...
    </button>
  </ContextMenu>

  <PromptDialog
    :open="promptKind !== null"
    :title="promptTitle"
    :value="promptDraft"
    :busy="promptBusy"
    :validate="validateRemoteEntryName"
    :label="promptKind === 'editor-name' ? '显示名称' : '名称'"
    @confirm="confirmPrompt"
    @cancel="promptKind = null"
  />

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

  <ConfirmDialog
    :open="quickDeleting !== null"
    title="快速删除"
    :message="`确定用 rm -rf 删除「${quickDeleting?.name ?? ''}」吗？`"
    detail="通过 SSH 执行 rm -rf，比逐项删除更快，同样无法撤销。"
    confirm-label="删除"
    danger
    :busy="deleteBusy"
    @confirm="confirmQuickDelete"
    @cancel="quickDeleting = null"
  />

  <SftpPermissionsDialog
    :open="permissionsEntry !== null"
    :entry="permissionsEntry"
    :busy="permissionsBusy"
    @confirm="confirmPermissions"
    @cancel="permissionsEntry = null"
  />
</template>

<style scoped>
.menu-submenu {
  position: relative;
}

.menu-item--submenu {
  justify-content: space-between;
  min-width: 168px;
}

.menu-item--submenu::after {
  content: "▸";
  margin-left: var(--space-3);
  color: var(--text-muted);
  font-weight: 400;
}

.menu-submenu-panel {
  position: absolute;
  top: 0;
  left: calc(100% - 4px);
  z-index: 1;
  display: none;
  min-width: 156px;
  padding: var(--space-1);
  border-radius: var(--radius-md);
  background: var(--surface-raised);
  box-shadow: var(--shadow-md);
}

.menu-submenu:hover > .menu-submenu-panel,
.menu-submenu:focus-within > .menu-submenu-panel {
  display: grid;
}

.menu-item--current {
  color: var(--accent);
}
</style>
