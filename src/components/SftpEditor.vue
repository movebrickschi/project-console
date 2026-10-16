<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch } from "vue";

import { AUTO_SAVE_DELAY_MS, useSftpStore } from "../stores/sftp";
import { useUiStore } from "../stores/ui";
import { detectEditorLanguage, languageLabel, visualKindOf } from "../utils/editorLanguage";
import { formatDocument, supportsFormat } from "../utils/formatDocument";
import { iniStyleOf, parseIni } from "../utils/iniConfig";
import { parseStructured } from "../utils/jsonTree";
import { parseNginx } from "../utils/nginxConfig";
import { formatBytes, formatTimestamp } from "../utils/format";
import CodeEditor from "./CodeEditor.vue";
import IniVisualEditor from "./IniVisualEditor.vue";
import JsonVisualEditor from "./JsonVisualEditor.vue";
import NginxVisualEditor from "./NginxVisualEditor.vue";

/**
 * 远端文本文件的在线编辑器（覆盖在文件列表上的面板）。
 *
 * 任意文本都能打开、编辑、保存。源码模式是带语法高亮的 CodeMirror；
 * Nginx / JSON / YAML / INI·环境变量额外提供可视化表单。
 * 识别到的 JSON / YAML / Nginx / INI / XML / HTML / CSS / SQL 可一键格式化。
 * 保存模型：停止输入约 2.5 秒后防抖自动写回远端（store 负责），Ctrl+S 立即
 * 保存，关闭时若有未保存修改先保存再关。写回带上打开/上次保存时的 mtime，
 * 远端在此期间被别人改过会被守护进程拒绝并进入「保存失败」态，由用户选择
 * 「重试保存」覆盖或「放弃修改」。
 */
const sftp = useSftpStore();
const ui = useUiStore();

type EditorMode = "visual" | "source";

/** Footer hint follows the store's real debounce instead of a hard-coded 1 秒. */
const autoSaveSeconds = AUTO_SAVE_DELAY_MS / 1000;

const cursorLine = ref(1);
const cursorColumn = ref(1);
const wrap = ref(true);
const mode = ref<EditorMode>("source");

const state = computed(() => sftp.editor);
const language = computed(() =>
  state.value === null ? "plain" : detectEditorLanguage(state.value.name, state.value.path),
);
const visualKind = computed(() => visualKindOf(language.value));
const visualAvailable = computed(() => visualKind.value !== null);
const visualReady = computed(() => {
  if (state.value === null || visualKind.value === null) {
    return false;
  }
  const content = state.value.content;
  switch (visualKind.value) {
    case "nginx":
      return parseNginx(content).ok;
    case "json":
      return parseStructured(content, "json").ok;
    case "yaml":
      return parseStructured(content, "yaml").ok;
    case "ini":
      return parseIni(content).ok;
  }
});
const iniStyle = computed(() => (state.value === null ? "ini" : iniStyleOf(state.value.name)));
const formatSupported = computed(() => supportsFormat(language.value));

const statusLabel = computed(() => {
  switch (state.value?.status) {
    case "saved":
      return "已保存";
    case "dirty":
      return "有未保存修改";
    case "saving":
      return "保存中…";
    case "failed":
      return "保存失败";
    default:
      return "";
  }
});

const lineCount = computed(() => {
  const content = state.value?.content ?? "";
  let lines = 1;
  for (const character of content) {
    if (character === "\n") {
      lines += 1;
    }
  }
  return lines;
});

function defaultMode(): EditorMode {
  return visualReady.value ? "visual" : "source";
}

function onCursor(position: { line: number; column: number }): void {
  cursorLine.value = position.line;
  cursorColumn.value = position.column;
}

function onContent(content: string): void {
  sftp.updateEditorContent(content);
}

function formatContent(): void {
  const current = state.value;
  if (current === null || !formatSupported.value) {
    return;
  }
  const result = formatDocument(current.content, language.value, current.name);
  if (!result.ok) {
    ui.notify("error", `格式化失败：${result.message}`);
    return;
  }
  if (result.text !== current.content) {
    sftp.updateEditorContent(result.text);
  }
}

function onGlobalKeydown(event: KeyboardEvent): void {
  if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === "s") {
    event.preventDefault();
    void sftp.saveEditor();
    return;
  }
  if (event.shiftKey && event.altKey && event.key.toLowerCase() === "f") {
    event.preventDefault();
    formatContent();
    return;
  }
  if (event.key === "Escape" && state.value !== null) {
    // Form/confirm overlays and the hosts drawer sit above the editor.
    if (document.querySelector(".overlay, .hosts-drawer-backdrop") !== null) {
      return;
    }
    event.preventDefault();
    event.stopPropagation();
    void sftp.closeEditor();
  }
}

watch(
  () => state.value?.path ?? "",
  () => {
    mode.value = defaultMode();
    cursorLine.value = 1;
    cursorColumn.value = 1;
  },
  { immediate: true },
);

onMounted(() => {
  document.addEventListener("keydown", onGlobalKeydown, true);
});

onBeforeUnmount(() => {
  document.removeEventListener("keydown", onGlobalKeydown, true);
});
</script>

<template>
  <div v-if="state !== null" class="editor card" role="dialog" :aria-label="`编辑 ${state.name}`">
    <header class="editor-header">
      <div class="editor-title">
        <strong class="editor-name">{{ state.name }}</strong>
        <span class="editor-path mono muted" :title="state.path">{{ state.path }}</span>
      </div>
      <div class="editor-actions">
        <div v-if="visualAvailable" class="mode-switch" role="tablist" aria-label="编辑模式">
          <button
            type="button"
            role="tab"
            class="button button--small"
            :aria-selected="mode === 'visual'"
            :class="{ 'button--primary': mode === 'visual' }"
            @click="mode = 'visual'"
          >
            可视化
          </button>
          <button
            type="button"
            role="tab"
            class="button button--small"
            :aria-selected="mode === 'source'"
            :class="{ 'button--primary': mode === 'source' }"
            @click="mode = 'source'"
          >
            源码
          </button>
        </div>
        <button
          v-if="formatSupported"
          type="button"
          class="button button--small"
          title="按当前格式美化（Shift+Alt+F）"
          @click="formatContent"
        >
          格式化
        </button>
        <span class="editor-status" :data-status="state.status">{{ statusLabel }}</span>
        <button
          v-if="state.status === 'failed'"
          type="button"
          class="button"
          @click="sftp.saveEditor({ force: true })"
        >
          重试保存
        </button>
        <button
          v-if="state.status === 'failed'"
          type="button"
          class="button button--danger"
          @click="sftp.discardEditor()"
        >
          放弃修改
        </button>
        <button type="button" class="button" @click="sftp.closeEditor()">关闭</button>
      </div>
    </header>

    <p v-if="state.errorMessage !== null" class="editor-error" role="alert">
      {{ state.errorMessage }}
    </p>

    <div class="editor-body">
      <NginxVisualEditor
        v-if="visualKind === 'nginx' && mode === 'visual'"
        :model-value="state.content"
        @update:model-value="onContent"
      />
      <JsonVisualEditor
        v-else-if="(visualKind === 'json' || visualKind === 'yaml') && mode === 'visual'"
        :model-value="state.content"
        :syntax="visualKind === 'yaml' ? 'yaml' : 'json'"
        @update:model-value="onContent"
      />
      <IniVisualEditor
        v-else-if="visualKind === 'ini' && mode === 'visual'"
        :model-value="state.content"
        :ini-style="iniStyle"
        @update:model-value="onContent"
      />
      <CodeEditor
        v-else
        :model-value="state.content"
        :language="language"
        :wrap="wrap"
        :active="mode === 'source'"
        @update:model-value="onContent"
        @cursor="onCursor"
      />
    </div>

    <footer class="editor-footer muted">
      <span v-if="mode === 'source'">行 {{ cursorLine }}，列 {{ cursorColumn }}</span>
      <span v-else>可视化</span>
      <span>{{ languageLabel(language) }}</span>
      <span>共 {{ lineCount }} 行 · {{ formatBytes(state.size) }}</span>
      <span>远端修改时间：{{ formatTimestamp(state.modifiedAt) }}</span>
      <label v-if="mode === 'source'" class="wrap-toggle">
        <input v-model="wrap" type="checkbox" />
        自动换行
      </label>
      <span class="editor-shortcut">
        Ctrl+S 立即保存 · 停止输入 {{ autoSaveSeconds }} 秒自动保存<span v-if="mode === 'source'"> · Ctrl+F 查找</span>
        <span v-if="formatSupported"> · Shift+Alt+F 格式化</span>
      </span>
    </footer>
  </div>
</template>

<style scoped>
.editor {
  position: absolute;
  inset: 0;
  z-index: 10;
  display: grid;
  grid-template-rows: auto auto minmax(0, 1fr) auto;
  gap: var(--space-2);
  padding: var(--space-3);
  box-shadow: var(--shadow-lg);
}

/* 没有错误行时收起那一格。 */
.editor:not(:has(.editor-error)) {
  grid-template-rows: auto minmax(0, 1fr) auto;
}

.editor-header {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--space-3);
  min-width: 0;
}

.editor-title {
  display: flex;
  align-items: baseline;
  gap: var(--space-2);
  min-width: 0;
}

.editor-name {
  flex: none;
  color: var(--text-strong);
  font-size: 13px;
}

.editor-path {
  min-width: 0;
  overflow: hidden;
  font-size: 11px;
  white-space: nowrap;
  text-overflow: ellipsis;
}

.editor-actions {
  display: flex;
  flex: none;
  align-items: center;
  gap: var(--space-2);
}

.mode-switch {
  display: flex;
  gap: 2px;
  padding: 2px;
  border-radius: var(--radius-sm);
  background: var(--surface-sunken);
}

.editor-status {
  padding: 2px var(--space-2);
  border-radius: var(--radius-sm);
  font-size: 11px;
  font-weight: 600;
}

.editor-status[data-status="saved"] {
  color: var(--state-running);
  background: var(--state-running-soft, var(--surface-sunken));
}

.editor-status[data-status="dirty"] {
  color: var(--state-warn);
  background: var(--state-warn-soft, var(--surface-sunken));
}

.editor-status[data-status="saving"] {
  color: var(--text-muted);
  background: var(--surface-sunken);
}

.editor-status[data-status="failed"] {
  color: var(--state-error);
  background: var(--state-error-soft);
}

.editor-error {
  padding: var(--space-2);
  border-radius: var(--radius-sm);
  color: var(--state-error);
  background: var(--state-error-soft);
  font-size: 12px;
  overflow-wrap: anywhere;
}

.editor-body {
  display: grid;
  min-height: 0;
  overflow: hidden;
}

.editor-footer {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--space-3);
  font-size: 11px;
}

.wrap-toggle {
  display: inline-flex;
  align-items: center;
  gap: var(--space-1);
  cursor: pointer;
}

.editor-shortcut {
  margin-left: auto;
}
</style>
