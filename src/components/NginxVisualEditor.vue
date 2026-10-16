<script setup lang="ts">
import { computed, ref, watch } from "vue";

import ConfirmDialog from "./ConfirmDialog.vue";
import SelectMenu from "./SelectMenu.vue";
import {
  defaultNginxPath,
  formatNginxArgs,
  insertNginxChild,
  nginxBlockHints,
  nginxBlockLabel,
  nginxChildren,
  nginxDirectiveHints,
  nginxOutline,
  nginxParentName,
  parseNginx,
  parseNginxArgs,
  removeNginxNode,
  replaceNginxNode,
  serializeNginx,
  nginxTemplate,
  type NginxDocument,
  type NginxNode,
} from "../utils/nginxConfig";

/**
 * Nginx 配置的结构化编辑器：左侧块树，右侧指令表单。
 * 编辑会按统一缩进序列化回文本；解析失败时只展示错误，不改源码。
 */
const props = defineProps<{
  modelValue: string;
}>();

const emit = defineEmits<{
  "update:modelValue": [string];
}>();

const document = ref<NginxDocument>({ children: [] });
const selectedPath = ref<number[]>([]);
const pendingDelete = ref<number[] | null>(null);
const addDirectiveName = ref("");
const addBlockId = ref("");

const parsed = computed(() => parseNginx(props.modelValue));
const outline = computed(() => nginxOutline(document.value.children));
const selectedChildren = computed(() => nginxChildren(document.value, selectedPath.value));
const selectedNode = computed(() => {
  if (selectedPath.value.length === 0) {
    return null;
  }
  const children = nginxChildren(document.value, selectedPath.value.slice(0, -1));
  const index = selectedPath.value[selectedPath.value.length - 1];
  if (children === null || index === undefined) {
    return null;
  }
  return children[index] ?? null;
});
const selectedBlock = computed(() => {
  const node = selectedNode.value;
  return node !== null && node.kind === "block" ? node : null;
});
const parentName = computed(() => nginxParentName(document.value, selectedPath.value));
const directiveHints = computed(() => nginxDirectiveHints(parentName.value));
const blockHints = computed(() => nginxBlockHints(parentName.value));
const selectedKey = computed(() => selectedPath.value.join(".") || "root");

watch(
  () => props.modelValue,
  (value) => {
    const result = parseNginx(value);
    if (!result.ok) {
      return;
    }
    if (
      document.value.children.length > 0 &&
      serializeNginx(result.document) === serializeNginx(document.value)
    ) {
      return;
    }
    const resetSelection =
      document.value.children.length === 0 ||
      nginxChildren(result.document, selectedPath.value) === null;
    document.value = result.document;
    if (resetSelection) {
      selectedPath.value = defaultNginxPath(result.document);
    }
  },
  { immediate: true },
);

watch(
  directiveHints,
  (hints) => {
    addDirectiveName.value = hints[0]?.name ?? "include";
  },
  { immediate: true },
);

watch(
  blockHints,
  (hints) => {
    addBlockId.value = hints[0]?.id ?? "";
  },
  { immediate: true },
);

function commit(next: NginxDocument): void {
  document.value = next;
  emit("update:modelValue", serializeNginx(next));
}

function select(path: number[]): void {
  selectedPath.value = path;
}

function isSelected(path: number[]): boolean {
  if (path.length !== selectedPath.value.length) {
    return false;
  }
  return path.every((index, offset) => selectedPath.value[offset] === index);
}

function childPath(index: number): number[] {
  return [...selectedPath.value, index];
}

function updateDirective(index: number, patch: { name?: string; argsText?: string }): void {
  const children = selectedChildren.value;
  const current = children?.[index];
  if (current === undefined || current.kind !== "directive") {
    return;
  }
  const next: NginxNode = {
    kind: "directive",
    name: patch.name ?? current.name,
    args: patch.argsText === undefined ? current.args : parseNginxArgs(patch.argsText),
  };
  commit(replaceNginxNode(document.value, childPath(index), next));
}

function updateComment(index: number, text: string): void {
  commit(replaceNginxNode(document.value, childPath(index), { kind: "comment", text }));
}

function updateBlockHeader(name: string, argsText: string): void {
  const block = selectedBlock.value;
  if (block === null) {
    return;
  }
  commit(
    replaceNginxNode(document.value, selectedPath.value, {
      ...block,
      name: name.trim() === "" ? block.name : name.trim(),
      args: parseNginxArgs(argsText),
    }),
  );
}

function addDirective(name: string, placeholder: string): void {
  const trimmed = name.trim();
  if (trimmed === "") {
    return;
  }
  commit(
    insertNginxChild(document.value, selectedPath.value, {
      kind: "directive",
      name: trimmed,
      args: parseNginxArgs(placeholder),
    }),
  );
}

function addComment(): void {
  commit(insertNginxChild(document.value, selectedPath.value, { kind: "comment", text: "" }));
}

function addBlock(id: string): void {
  if (id === "" || id === "undefined") {
    return;
  }
  const node = nginxTemplate(id);
  const next = insertNginxChild(document.value, selectedPath.value, node);
  commit(next);
  const children = nginxChildren(next, selectedPath.value);
  if (children !== null && children.length > 0) {
    selectedPath.value = [...selectedPath.value, children.length - 1];
  }
}

function requestRemove(path: number[]): void {
  const parent = path.length <= 1 ? document.value.children : nginxChildren(document.value, path.slice(0, -1));
  const index = path[path.length - 1];
  const node = parent !== null && index !== undefined ? parent[index] : undefined;
  if (node !== undefined && node.kind === "block" && node.children.length > 0) {
    pendingDelete.value = path;
    return;
  }
  removeAt(path);
}

function removeAt(path: number[]): void {
  const next = removeNginxNode(document.value, path);
  commit(next);
  if (isPrefix(path, selectedPath.value) || isSelected(path)) {
    selectedPath.value = path.slice(0, -1);
  } else {
    // An earlier sibling of the selection (or of one of its ancestors) went
    // away: shift that index down, or the form would jump to the next block.
    const depth = path.length - 1;
    const removed = path[depth];
    const current = selectedPath.value[depth];
    if (
      removed !== undefined &&
      current !== undefined &&
      current > removed &&
      isPrefix(path.slice(0, -1), selectedPath.value)
    ) {
      const shifted = [...selectedPath.value];
      shifted[depth] = current - 1;
      selectedPath.value = shifted;
    }
  }
  pendingDelete.value = null;
}

function isPrefix(prefix: number[], path: number[]): boolean {
  if (prefix.length === 0) {
    return true;
  }
  if (prefix.length > path.length) {
    return false;
  }
  return prefix.every((index, offset) => path[offset] === index);
}

function confirmDelete(): void {
  const path = pendingDelete.value;
  if (path !== null) {
    removeAt(path);
  }
}

function openChild(index: number): void {
  const child = selectedChildren.value?.[index];
  if (child?.kind === "block") {
    selectedPath.value = childPath(index);
  }
}
</script>

<template>
  <div class="nginx">
    <div v-if="!parsed.ok" class="nginx-error" role="alert">
      <strong>无法解析为 Nginx 配置</strong>
      <p>第 {{ parsed.line }} 行，第 {{ parsed.column }} 列：{{ parsed.message }}</p>
      <p class="field-hint">到源码模式修正语法后再回来。可视化保存会按 4 空格缩进重排配置。</p>
    </div>

    <template v-else>
      <aside class="nginx-tree scroll-y" aria-label="配置结构">
        <button
          type="button"
          class="tree-item"
          :class="{ 'tree-item--current': selectedPath.length === 0 }"
          @click="select([])"
        >
          根配置
        </button>
        <button
          v-for="item in outline"
          :key="item.path.join('.')"
          type="button"
          class="tree-item"
          :class="{ 'tree-item--current': isSelected(item.path) }"
          :style="{ paddingLeft: `${item.depth * 14 + 10}px` }"
          @click="select(item.path)"
        >
          {{ item.label }}
        </button>
        <p v-if="outline.length === 0" class="tree-empty muted">还没有 server / location 块</p>
      </aside>

      <section class="nginx-form scroll-y" :aria-label="selectedBlock ? nginxBlockLabel(selectedBlock) : '根配置'">
        <header class="form-header">
          <template v-if="selectedBlock !== null">
            <div class="field">
              <label :for="`nginx-block-name-${selectedKey}`">块</label>
              <input
                :id="`nginx-block-name-${selectedKey}`"
                class="input mono"
                :value="selectedBlock.name"
                @change="updateBlockHeader(($event.target as HTMLInputElement).value, formatNginxArgs(selectedBlock.args))"
              />
            </div>
            <div class="field field--grow">
              <label :for="`nginx-block-args-${selectedKey}`">参数</label>
              <input
                :id="`nginx-block-args-${selectedKey}`"
                class="input mono"
                :value="formatNginxArgs(selectedBlock.args)"
                :placeholder="selectedBlock.name === 'location' ? '/ 或 ~ \\.php$' : '可选'"
                @change="updateBlockHeader(selectedBlock.name, ($event.target as HTMLInputElement).value)"
              />
            </div>
          </template>
          <p v-else class="form-title">根配置里的指令（user、pid、events、http）</p>
        </header>

        <div class="chips" aria-label="常用指令">
          <button
            v-for="hint in directiveHints"
            :key="hint.name"
            type="button"
            class="button button--small"
            @click="addDirective(hint.name, hint.placeholder)"
          >
            + {{ hint.name }}
          </button>
        </div>

        <div class="rows">
          <template v-for="(child, index) in selectedChildren ?? []" :key="`${selectedKey}-${index}`">
            <div v-if="child.kind === 'directive'" class="row">
              <input
                class="input mono name-input"
                :value="child.name"
                :list="`nginx-dir-${selectedKey}`"
                :aria-label="`指令 ${index + 1} 名`"
                @change="updateDirective(index, { name: ($event.target as HTMLInputElement).value })"
              />
              <input
                class="input mono"
                :value="formatNginxArgs(child.args)"
                :aria-label="`指令 ${index + 1} 参数`"
                @change="updateDirective(index, { argsText: ($event.target as HTMLInputElement).value })"
              />
              <button
                type="button"
                class="button button--icon"
                :aria-label="`删除指令 ${child.name}`"
                @click="requestRemove(childPath(index))"
              >
                ×
              </button>
            </div>

            <div v-else-if="child.kind === 'comment'" class="row">
              <span class="comment-mark muted">#</span>
              <input
                class="input"
                :value="child.text"
                :aria-label="`注释 ${index + 1}`"
                @change="updateComment(index, ($event.target as HTMLInputElement).value)"
              />
              <button
                type="button"
                class="button button--icon"
                :aria-label="`删除注释 ${index + 1}`"
                @click="requestRemove(childPath(index))"
              >
                ×
              </button>
            </div>

            <div v-else class="row row--block">
              <button type="button" class="block-open" @click="openChild(index)">
                <strong>{{ nginxBlockLabel(child) }}</strong>
                <span class="muted">{{ child.children.length }} 项</span>
              </button>
              <button type="button" class="button button--small" @click="openChild(index)">打开</button>
              <button
                type="button"
                class="button button--icon"
                :aria-label="`删除 ${nginxBlockLabel(child)}`"
                @click="requestRemove(childPath(index))"
              >
                ×
              </button>
            </div>
          </template>
          <p v-if="(selectedChildren ?? []).length === 0" class="muted empty">这个块还是空的，用下面的按钮添加指令或子块。</p>
        </div>

        <datalist :id="`nginx-dir-${selectedKey}`">
          <option v-for="hint in directiveHints" :key="hint.name" :value="hint.name" />
        </datalist>

        <footer class="form-footer">
          <div class="add">
            <SelectMenu
              v-model="addDirectiveName"
              aria-label="要添加的指令"
              :options="directiveHints.map((hint) => ({ value: hint.name, label: hint.name }))"
            />
            <button
              type="button"
              class="button"
              @click="addDirective(addDirectiveName, directiveHints.find((hint) => hint.name === addDirectiveName)?.placeholder ?? '')"
            >
              添加指令
            </button>
          </div>
          <div v-if="blockHints.length > 0" class="add">
            <SelectMenu
              v-model="addBlockId"
              aria-label="要添加的块"
              :options="blockHints.map((hint) => ({ value: hint.id, label: hint.label }))"
            />
            <button type="button" class="button button--primary" @click="addBlock(addBlockId)">添加块</button>
          </div>
          <button type="button" class="button button--ghost" @click="addComment">添加注释</button>
        </footer>
      </section>
    </template>

    <ConfirmDialog
      :open="pendingDelete !== null"
      title="删除块"
      message="确定删除这个配置块吗？其中的指令和子块都会去掉。"
      confirm-label="删除"
      danger
      @confirm="confirmDelete"
      @cancel="pendingDelete = null"
    />
  </div>
</template>

<style scoped>
.nginx {
  display: grid;
  grid-template-columns: minmax(180px, 240px) minmax(0, 1fr);
  height: 100%;
  min-height: 0;
  overflow: hidden;
  border: 1px solid var(--line-soft);
  border-radius: var(--radius-sm);
  background: var(--surface-code);
}

.nginx:has(.nginx-error) {
  grid-template-columns: minmax(0, 1fr);
}

.nginx-error {
  display: grid;
  align-content: start;
  gap: var(--space-2);
  padding: var(--space-4);
  color: var(--state-error);
  background: var(--state-error-soft);
}

.nginx-tree {
  display: flex;
  flex-direction: column;
  gap: 2px;
  padding: var(--space-2);
  border-right: 1px solid var(--line-soft);
  background: var(--surface-raised);
}

.tree-item {
  display: block;
  width: 100%;
  padding: 6px 10px;
  border: none;
  border-radius: var(--radius-sm);
  color: var(--text-default);
  background: transparent;
  font-size: 12px;
  font-weight: 600;
  text-align: left;
  cursor: pointer;
}

.tree-item:hover {
  background: var(--surface-hover);
}

.tree-item--current {
  color: var(--text-strong);
  background: var(--accent-soft);
}

.tree-empty,
.empty {
  padding: var(--space-3);
  font-size: 12px;
}

.nginx-form {
  display: flex;
  flex-direction: column;
  gap: var(--space-3);
  min-width: 0;
  padding: var(--space-3);
}

.form-header {
  display: flex;
  flex-wrap: wrap;
  gap: var(--space-3);
}

.form-title {
  margin: 0;
  color: var(--text-strong);
  font-size: 13px;
  font-weight: 650;
}

.field--grow {
  flex: 1;
  min-width: 160px;
}

.chips {
  display: flex;
  flex-wrap: wrap;
  gap: var(--space-1);
}

.rows {
  display: grid;
  gap: var(--space-2);
}

.row {
  display: grid;
  grid-template-columns: minmax(120px, 180px) minmax(0, 1fr) 30px;
  gap: var(--space-2);
  align-items: center;
}

.row--block {
  grid-template-columns: minmax(0, 1fr) auto 30px;
  padding: var(--space-1);
  border-radius: var(--radius-sm);
  background: var(--surface-raised);
  box-shadow: var(--shadow-sm);
}

.comment-mark {
  display: grid;
  place-items: center;
  font-family: var(--font-mono);
  font-weight: 700;
}

.block-open {
  display: flex;
  align-items: baseline;
  gap: var(--space-2);
  min-width: 0;
  padding: 6px var(--space-2);
  border: none;
  background: transparent;
  text-align: left;
  cursor: pointer;
}

.form-footer {
  display: flex;
  flex-wrap: wrap;
  gap: var(--space-2);
  margin-top: auto;
  padding-top: var(--space-2);
  border-top: 1px solid var(--line-soft);
}

.add {
  display: flex;
  gap: var(--space-2);
}

.add .select-menu {
  min-width: 160px;
}
</style>
