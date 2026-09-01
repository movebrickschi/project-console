<script setup lang="ts">
import { computed, ref, watch } from "vue";

import {
  defaultJsonValue,
  jsonDeleteAt,
  jsonInsertChild,
  jsonRenameKey,
  jsonSetAt,
  parseStructured,
  serializeStructured,
  type JsonPath,
  type StructuredSyntax,
} from "../utils/jsonTree";
import JsonTreeNode from "./JsonTreeNode.vue";

/**
 * JSON / YAML 的树形可视化编辑器。解析失败时只展示错误，不改源码。
 */
const props = defineProps<{
  modelValue: string;
  syntax: StructuredSyntax;
}>();

const emit = defineEmits<{
  "update:modelValue": [string];
}>();

const root = ref<unknown>({});
const parsed = computed(() => parseStructured(props.modelValue, props.syntax));
const syntaxLabel = computed(() => (props.syntax === "json" ? "JSON" : "YAML"));

watch(
  () => [props.modelValue, props.syntax] as const,
  ([value, syntax]) => {
    const result = parseStructured(value, syntax);
    if (!result.ok) {
      return;
    }
    if (serializeStructured(result.value, syntax) === serializeStructured(root.value, syntax)) {
      return;
    }
    root.value = result.value;
  },
  { immediate: true },
);

function commit(next: unknown): void {
  root.value = next;
  emit("update:modelValue", serializeStructured(next, props.syntax));
}

function onSet(path: JsonPath, value: unknown): void {
  commit(jsonSetAt(root.value, path, value));
}

function onRemove(path: JsonPath): void {
  commit(jsonDeleteAt(root.value, path));
}

function onRename(path: JsonPath, from: string, to: string): void {
  commit(jsonRenameKey(root.value, path, from, to));
}

function onInsert(path: JsonPath): void {
  commit(jsonInsertChild(root.value, path, defaultJsonValue("string")));
}
</script>

<template>
  <div class="json-visual">
    <div v-if="!parsed.ok" class="visual-error" role="alert">
      <strong>无法解析为 {{ syntaxLabel }}</strong>
      <p>{{ parsed.message }}</p>
      <p class="field-hint">到源码模式修正后再回来。可视化保存会按标准缩进重排文件。</p>
    </div>
    <div v-else class="json-tree scroll-y">
      <JsonTreeNode
        :value="root"
        :path="[]"
        @set="onSet"
        @remove="onRemove"
        @rename="onRename"
        @insert="onInsert"
      />
    </div>
  </div>
</template>

<style scoped>
.json-visual {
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

.json-tree {
  height: 100%;
  padding: var(--space-3);
}
</style>
