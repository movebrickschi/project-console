<script setup lang="ts">
import { computed } from "vue";

import {
  defaultJsonValue,
  isJsonObject,
  jsonTypeLabel,
  jsonTypeOf,
  type JsonPath,
  type JsonType,
} from "../utils/jsonTree";

defineOptions({ name: "JsonTreeNode" });

const JSON_TYPES: JsonType[] = ["string", "number", "boolean", "null", "object", "array"];

const props = defineProps<{
  value: unknown;
  path: JsonPath;
  keyName?: string;
  index?: number;
}>();

const emit = defineEmits<{
  set: [path: JsonPath, value: unknown];
  remove: [path: JsonPath];
  rename: [path: JsonPath, from: string, to: string];
  insert: [path: JsonPath];
}>();

const type = computed(() => jsonTypeOf(props.value));
const entries = computed(() => (isJsonObject(props.value) ? Object.entries(props.value) : []));
const items = computed(() => (Array.isArray(props.value) ? props.value : []));
const childPath = computed(() => {
  if (props.keyName !== undefined) {
    return [...props.path, props.keyName];
  }
  if (props.index !== undefined) {
    return [...props.path, props.index];
  }
  return props.path;
});
const canRemove = computed(() => props.keyName !== undefined || props.index !== undefined);

function onType(event: Event): void {
  const next = (event.target as HTMLSelectElement).value as JsonType;
  emit("set", childPath.value, defaultJsonValue(next));
}

function onString(event: Event): void {
  emit("set", childPath.value, (event.target as HTMLInputElement).value);
}

function onNumber(event: Event): void {
  const text = (event.target as HTMLInputElement).value.trim();
  const parsed = Number(text);
  emit("set", childPath.value, Number.isFinite(parsed) ? parsed : 0);
}

function onBoolean(event: Event): void {
  emit("set", childPath.value, (event.target as HTMLSelectElement).value === "true");
}

function onRename(event: Event): void {
  if (props.keyName === undefined) {
    return;
  }
  emit("rename", props.path, props.keyName, (event.target as HTMLInputElement).value);
}
</script>

<template>
  <div class="node" :style="{ paddingLeft: path.length === 0 && keyName === undefined && index === undefined ? '0' : undefined }">
    <div class="row">
      <input
        v-if="keyName !== undefined"
        class="input mono key"
        :value="keyName"
        :aria-label="`字段名 ${keyName}`"
        @change="onRename"
      />
      <span v-else-if="index !== undefined" class="index muted">{{ index }}</span>
      <select class="select type" :value="type" :aria-label="`类型 ${jsonTypeLabel(type)}`" @change="onType">
        <option v-for="option in JSON_TYPES" :key="option" :value="option">{{ jsonTypeLabel(option) }}</option>
      </select>
      <input
        v-if="type === 'string'"
        class="input"
        :value="typeof value === 'string' ? value : ''"
        :aria-label="keyName ?? `项 ${index ?? '根'}`"
        @change="onString"
      />
      <input
        v-else-if="type === 'number'"
        class="input mono"
        :value="typeof value === 'number' ? String(value) : '0'"
        :aria-label="keyName ?? `项 ${index ?? '根'}`"
        @change="onNumber"
      />
      <select
        v-else-if="type === 'boolean'"
        class="select"
        :value="value === true ? 'true' : 'false'"
        :aria-label="keyName ?? `项 ${index ?? '根'}`"
        @change="onBoolean"
      >
        <option value="true">true</option>
        <option value="false">false</option>
      </select>
      <span v-else-if="type === 'null'" class="muted">null</span>
      <span v-else class="muted">{{ type === "object" ? `${entries.length} 个字段` : `${items.length} 项` }}</span>
      <button
        v-if="canRemove"
        type="button"
        class="button button--icon"
        :aria-label="`删除 ${keyName ?? index}`"
        @click="emit('remove', childPath)"
      >
        ×
      </button>
    </div>

    <div v-if="type === 'object' || type === 'array'" class="children">
      <JsonTreeNode
        v-for="[childKey, childValue] in entries"
        :key="`k-${childKey}`"
        :value="childValue"
        :path="childPath"
        :key-name="childKey"
        @set="(path, next) => emit('set', path, next)"
        @remove="(path) => emit('remove', path)"
        @rename="(path, from, to) => emit('rename', path, from, to)"
        @insert="(path) => emit('insert', path)"
      />
      <JsonTreeNode
        v-for="(childValue, childIndex) in items"
        :key="`i-${childIndex}`"
        :value="childValue"
        :path="childPath"
        :index="childIndex"
        @set="(path, next) => emit('set', path, next)"
        @remove="(path) => emit('remove', path)"
        @rename="(path, from, to) => emit('rename', path, from, to)"
        @insert="(path) => emit('insert', path)"
      />
      <button type="button" class="button button--small add" @click="emit('insert', childPath)">
        {{ type === "object" ? "添加字段" : "添加项" }}
      </button>
    </div>
  </div>
</template>

<style scoped>
.node {
  display: grid;
  gap: var(--space-1);
}

.row {
  display: grid;
  grid-template-columns: minmax(90px, 160px) 88px minmax(0, 1fr) 30px;
  gap: var(--space-2);
  align-items: center;
}

.row:not(:has(.key)):not(:has(.index)) {
  grid-template-columns: 88px minmax(0, 1fr);
}

.index {
  font-family: var(--font-mono);
  font-size: 12px;
}

.children {
  display: grid;
  gap: var(--space-1);
  margin-left: var(--space-4);
  padding-left: var(--space-3);
  border-left: 1px solid var(--line-soft);
}

.add {
  justify-self: start;
}
</style>
