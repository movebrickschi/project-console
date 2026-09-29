<script setup lang="ts">
import { computed } from "vue";

import type { SftpEntry, SftpSessionId } from "../api/generated";
import { useSftpStore } from "../stores/sftp";
import { posixParent } from "../utils/posix";

/**
 * 目录树的一个节点，递归渲染子目录和文件。
 *
 * 懒加载：只有节点被展开时才向守护进程 list 它的子目录（结果缓存在
 * store 的 `treeChildren` 里），折叠再展开不重复请求。
 */
const props = withDefaults(
  defineProps<{
    sessionId: SftpSessionId;
    /** 该节点对应的绝对路径。 */
    path: string;
    /** 展示名；根节点显示 “/”。 */
    label: string;
    depth: number;
    isDir?: boolean;
  }>(),
  { isDir: true },
);

const emit = defineEmits<{
  entryMenu: [payload: { entry: SftpEntry; event: MouseEvent }];
}>();

const sftp = useSftpStore();

const browse = computed(() => sftp.browseOf(props.sessionId));
const expanded = computed(() => browse.value.expandedPaths.has(props.path));
const children = computed(() => {
  const items = browse.value.treeChildren.get(props.path);
  if (items === undefined) {
    return undefined;
  }
  return [...items].sort((left, right) => {
    if (left.isDir !== right.isDir) {
      return left.isDir ? -1 : 1;
    }
    return left.name.localeCompare(right.name);
  });
});
const treeError = computed(() => browse.value.treeErrors.get(props.path) ?? null);

function retryLoad(): void {
  void sftp.retryTreeNode(props.sessionId, props.path);
}
const isCurrent = computed(
  () => browse.value.selectedPath === props.path || browse.value.currentPath === props.path,
);

function toggle(): void {
  if (!props.isDir) {
    return;
  }
  sftp.toggleTreeNode(props.sessionId, props.path);
}

function openHere(): void {
  if (props.isDir) {
    void sftp.loadDirectory(props.sessionId, props.path);
    return;
  }
  sftp.selectPath(props.sessionId, props.path);
}

function openFile(): void {
  if (props.isDir) {
    return;
  }
  const entry =
    browse.value.entries.find((item) => item.path === props.path) ??
    childrenOfParent()?.find((item) => item.path === props.path);
  if (entry !== undefined) {
    void sftp.openEntry(props.sessionId, entry);
  }
}

function childrenOfParent() {
  return browse.value.treeChildren.get(posixParent(props.path));
}

function selfEntry(): SftpEntry {
  return (
    browse.value.entries.find((item) => item.path === props.path) ??
    childrenOfParent()?.find((item) => item.path === props.path) ?? {
      name: props.label,
      path: props.path,
      isDir: props.isDir,
      isSymlink: false,
      size: 0,
      modifiedAt: null,
      permissions: props.isDir ? "drwxr-xr-x" : "-rw-r--r--",
      owner: "-",
      group: "-",
    }
  );
}

function onContextMenu(event: MouseEvent): void {
  event.preventDefault();
  event.stopPropagation();
  emit("entryMenu", { entry: selfEntry(), event });
}
</script>

<template>
  <div class="tree-node">
    <div
      class="tree-row"
      :class="{ 'tree-row--current': isCurrent, 'tree-row--file': !isDir }"
      :style="{ paddingLeft: `${depth * 14 + 4}px` }"
      @contextmenu="onContextMenu"
    >
      <button
        v-if="isDir"
        type="button"
        class="tree-toggle"
        :class="{ 'tree-toggle--open': expanded }"
        :aria-label="expanded ? `折叠 ${label}` : `展开 ${label}`"
        :aria-expanded="expanded"
        @click="toggle"
      >
        <svg viewBox="0 0 12 12" width="10" height="10" aria-hidden="true">
          <path d="M4 2.5 8 6 4 9.5" fill="none" stroke="currentColor" stroke-width="1.5" />
        </svg>
      </button>
      <span v-else class="tree-toggle tree-toggle--leaf" aria-hidden="true"></span>
      <button
        type="button"
        class="tree-label"
        :title="path"
        @click="openHere"
        @dblclick="openFile"
      >
        <svg
          class="tree-icon"
          :class="isDir ? 'tree-icon--dir' : 'tree-icon--file'"
          viewBox="0 0 16 16"
          width="14"
          height="14"
          fill="none"
          stroke="currentColor"
          stroke-width="1.3"
          aria-hidden="true"
        >
          <path
            v-if="isDir"
            d="M2 5c0-.8.6-1.5 1.5-1.5h2l1.2 1.2H12c.9 0 1.5.7 1.5 1.5v5c0 .8-.6 1.5-1.5 1.5H3.5C2.6 12.7 2 12 2 11.2z"
          />
          <path v-else d="M4 1.75h5l3 3v9.5H4z" />
        </svg>
        <span class="tree-name">{{ label }}</span>
      </button>
    </div>

    <template v-if="isDir && expanded">
      <p
        v-if="treeError !== null"
        class="tree-hint tree-hint--error"
        :style="{ paddingLeft: `${(depth + 1) * 14 + 22}px` }"
        role="alert"
      >
        加载失败：{{ treeError }}
        <button type="button" class="tree-retry" @click="retryLoad">重试</button>
      </p>
      <p v-else-if="children === undefined" class="tree-hint muted" :style="{ paddingLeft: `${(depth + 1) * 14 + 22}px` }">
        加载中…
      </p>
      <p
        v-else-if="children.length === 0"
        class="tree-hint muted"
        :style="{ paddingLeft: `${(depth + 1) * 14 + 22}px` }"
      >
        空目录
      </p>
      <SftpDirectoryTree
        v-for="child in children"
        v-else
        :key="child.path"
        :session-id="sessionId"
        :path="child.path"
        :label="child.name"
        :depth="depth + 1"
        :is-dir="child.isDir"
        @entry-menu="emit('entryMenu', $event)"
      />
    </template>
  </div>
</template>

<style scoped>
.tree-row {
  display: flex;
  align-items: center;
  gap: 2px;
  border-radius: var(--radius-sm);
}

.tree-row:hover {
  background: var(--surface-hover);
}

.tree-row--current {
  color: var(--state-running);
  background: var(--state-running-soft);
}

.tree-toggle {
  display: grid;
  flex: none;
  place-items: center;
  width: 18px;
  height: 22px;
  border: none;
  background: transparent;
  color: var(--text-muted);
  cursor: pointer;
}

.tree-toggle--leaf {
  cursor: default;
}

.tree-toggle svg {
  transition: transform var(--transition);
}

.tree-toggle--open svg {
  transform: rotate(90deg);
}

.tree-label {
  display: flex;
  flex: 1;
  align-items: center;
  gap: var(--space-1);
  min-width: 0;
  padding: 2px var(--space-1);
  border: none;
  background: transparent;
  color: inherit;
  font-size: 12px;
  text-align: left;
  cursor: pointer;
}

.tree-icon {
  flex: none;
}

.tree-icon--dir {
  color: var(--state-warn);
}

.tree-icon--file {
  color: var(--text-muted);
}

.tree-name {
  overflow: hidden;
  white-space: nowrap;
  text-overflow: ellipsis;
}

.tree-hint {
  padding-top: 2px;
  padding-bottom: 2px;
  font-size: 11px;
}

.tree-hint--error {
  color: var(--state-error);
}

.tree-retry {
  margin-left: var(--space-1);
  border: none;
  background: transparent;
  color: var(--accent);
  font-size: 11px;
  cursor: pointer;
  text-decoration: underline;
}
</style>
