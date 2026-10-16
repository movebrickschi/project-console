<script setup lang="ts">
import { computed, ref, watch } from "vue";

import {
  insertIniChild,
  parseIni,
  removeIniNode,
  replaceIniNode,
  serializeIni,
  type IniDocument,
  type IniStyle,
} from "../utils/iniConfig";

/**
 * .ini / .env 键值可视化编辑器。节展开为分组；解析失败时只展示错误。
 */
const props = defineProps<{
  modelValue: string;
  iniStyle: IniStyle;
}>();

const emit = defineEmits<{
  "update:modelValue": [string];
}>();

const document = ref<IniDocument>({ children: [] });
const parsed = computed(() => parseIni(props.modelValue));

watch(
  () => [props.modelValue, props.iniStyle] as const,
  ([value, style]) => {
    const result = parseIni(value);
    if (!result.ok) {
      return;
    }
    if (serializeIni(result.document, style) === serializeIni(document.value, style)) {
      return;
    }
    document.value = result.document;
  },
  { immediate: true },
);

function commit(next: IniDocument): void {
  document.value = next;
  emit("update:modelValue", serializeIni(next, props.iniStyle));
}

function pairAt(path: number[]) {
  const [head, tail] = path;
  const top = head === undefined ? undefined : document.value.children[head];
  const node = tail === undefined || top?.kind !== "section" ? top : top.children[tail];
  return node?.kind === "pair" ? node : null;
}

function updatePair(path: number[], key: string, value: string): void {
  // Keep the quote style the file used so editing one value does not
  // requote or unquote it.
  const quote = pairAt(path)?.quote;
  commit(
    replaceIniNode(
      document.value,
      path,
      quote === undefined ? { kind: "pair", key, value } : { kind: "pair", key, value, quote },
    ),
  );
}

function updateComment(path: number[], text: string): void {
  commit(replaceIniNode(document.value, path, { kind: "comment", text }));
}

function updateSectionName(index: number, name: string): void {
  const section = document.value.children[index];
  if (section === undefined || section.kind !== "section") {
    return;
  }
  commit(replaceIniNode(document.value, [index], { ...section, name }));
}

function addPair(parentPath: number[]): void {
  commit(insertIniChild(document.value, parentPath, { kind: "pair", key: "KEY", value: "" }));
}

function addComment(parentPath: number[]): void {
  commit(insertIniChild(document.value, parentPath, { kind: "comment", text: "" }));
}

function addSection(): void {
  commit(
    insertIniChild(document.value, [], { kind: "section", name: "section", children: [] }),
  );
}
</script>

<template>
  <div class="ini">
    <div v-if="!parsed.ok" class="visual-error" role="alert">
      <strong>无法解析为配置文件</strong>
      <p>{{ parsed.message }}</p>
      <p class="field-hint">到源码模式修正后再回来。</p>
    </div>
    <div v-else class="ini-body scroll-y">
      <template v-for="(node, index) in document.children" :key="`r-${index}`">
        <div v-if="node.kind === 'pair'" class="row">
          <input
            class="input mono"
            :value="node.key"
            :aria-label="`键 ${node.key}`"
            @change="updatePair([index], ($event.target as HTMLInputElement).value, node.value)"
          />
          <input
            class="input mono"
            :value="node.value"
            :aria-label="`值 ${node.key}`"
            @change="updatePair([index], node.key, ($event.target as HTMLInputElement).value)"
          />
          <button
            type="button"
            class="button button--icon"
            :aria-label="`删除 ${node.key}`"
            @click="commit(removeIniNode(document, [index]))"
          >
            ×
          </button>
        </div>
        <div v-else-if="node.kind === 'comment'" class="row">
          <span class="comment-mark muted">#</span>
          <input
            class="input"
            :value="node.text"
            :aria-label="`注释 ${index + 1}`"
            @change="updateComment([index], ($event.target as HTMLInputElement).value)"
          />
          <button
            type="button"
            class="button button--icon"
            :aria-label="`删除注释 ${index + 1}`"
            @click="commit(removeIniNode(document, [index]))"
          >
            ×
          </button>
        </div>
        <section v-else class="section">
          <header class="section-head">
            <input
              class="input mono"
              :value="node.name"
              :aria-label="`节名 ${node.name}`"
              @change="updateSectionName(index, ($event.target as HTMLInputElement).value)"
            />
            <button
              type="button"
              class="button button--icon"
              :aria-label="`删除节 ${node.name}`"
              @click="commit(removeIniNode(document, [index]))"
            >
              ×
            </button>
          </header>
          <div v-for="(child, childIndex) in node.children" :key="`s-${index}-${childIndex}`" class="row">
            <template v-if="child.kind === 'pair'">
              <input
                class="input mono"
                :value="child.key"
                :aria-label="`${node.name} 键 ${child.key}`"
                @change="updatePair([index, childIndex], ($event.target as HTMLInputElement).value, child.value)"
              />
              <input
                class="input mono"
                :value="child.value"
                :aria-label="`${node.name} 值 ${child.key}`"
                @change="updatePair([index, childIndex], child.key, ($event.target as HTMLInputElement).value)"
              />
            </template>
            <template v-else>
              <span class="comment-mark muted">#</span>
              <input
                class="input"
                :value="child.text"
                :aria-label="`${node.name} 注释 ${childIndex + 1}`"
                @change="updateComment([index, childIndex], ($event.target as HTMLInputElement).value)"
              />
            </template>
            <button
              type="button"
              class="button button--icon"
              :aria-label="`删除 ${node.name} 第 ${childIndex + 1} 行`"
              @click="commit(removeIniNode(document, [index, childIndex]))"
            >
              ×
            </button>
          </div>
          <div class="section-actions">
            <button type="button" class="button button--small" @click="addPair([index])">添加变量</button>
            <button type="button" class="button button--small" @click="addComment([index])">添加注释</button>
          </div>
        </section>
      </template>
      <p v-if="document.children.length === 0" class="muted empty">还没有键值，用下面的按钮添加。</p>
      <footer class="ini-footer">
        <button type="button" class="button" @click="addPair([])">添加变量</button>
        <button type="button" class="button" @click="addComment([])">添加注释</button>
        <button type="button" class="button button--primary" @click="addSection">添加节</button>
      </footer>
    </div>
  </div>
</template>

<style scoped>
.ini {
  height: 100%;
  min-height: 0;
  overflow: hidden;
  border: 1px solid var(--line-soft);
  border-radius: var(--radius-sm);
  background: var(--surface-code);
}

.visual-error {
  display: grid;
  gap: var(--space-2);
  padding: var(--space-4);
  color: var(--state-error);
  background: var(--state-error-soft);
}

.ini-body {
  display: grid;
  align-content: start;
  gap: var(--space-2);
  height: 100%;
  padding: var(--space-3);
}

.row {
  display: grid;
  grid-template-columns: minmax(120px, 200px) minmax(0, 1fr) 30px;
  gap: var(--space-2);
  align-items: center;
}

.comment-mark {
  display: grid;
  place-items: center;
  font-family: var(--font-mono);
  font-weight: 700;
}

.section {
  display: grid;
  gap: var(--space-2);
  padding: var(--space-2);
  border-radius: var(--radius-sm);
  background: var(--surface-raised);
  box-shadow: var(--shadow-sm);
}

.section-head {
  display: grid;
  grid-template-columns: minmax(0, 1fr) 30px;
  gap: var(--space-2);
}

.section-actions,
.ini-footer {
  display: flex;
  flex-wrap: wrap;
  gap: var(--space-2);
}

.ini-footer {
  margin-top: var(--space-2);
  padding-top: var(--space-2);
  border-top: 1px solid var(--line-soft);
}

.empty {
  font-size: 12px;
}
</style>
