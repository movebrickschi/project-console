<script setup lang="ts">
import { computed, ref } from "vue";

import { isSensitiveKey } from "../utils/format";
import type { EnvEntry } from "./types";

const props = defineProps<{
  modelValue: EnvEntry[];
  maxVars?: number;
}>();

const emit = defineEmits<{ "update:modelValue": [EnvEntry[]] }>();

const revealed = ref<Set<number>>(new Set());

const duplicateKeys = computed(() => {
  const seen = new Map<string, number>();
  const duplicates = new Set<string>();
  for (const entry of props.modelValue) {
    const key = entry.key.trim().toLocaleLowerCase();
    if (key === "") {
      continue;
    }
    const count = (seen.get(key) ?? 0) + 1;
    seen.set(key, count);
    if (count > 1) {
      duplicates.add(key);
    }
  }
  return duplicates;
});

function isDuplicate(entry: EnvEntry): boolean {
  return duplicateKeys.value.has(entry.key.trim().toLocaleLowerCase());
}

/** Credential-looking values stay masked until explicitly revealed. */
function isMasked(entry: EnvEntry, index: number): boolean {
  return isSensitiveKey(entry.key) && !revealed.value.has(index);
}

function toggleReveal(index: number): void {
  const next = new Set(revealed.value);
  if (next.has(index)) {
    next.delete(index);
  } else {
    next.add(index);
  }
  revealed.value = next;
}

function update(index: number, patch: Partial<EnvEntry>): void {
  emit(
    "update:modelValue",
    props.modelValue.map((entry, position) =>
      position === index ? { ...entry, ...patch } : entry,
    ),
  );
}

function add(): void {
  if (props.modelValue.length >= (props.maxVars ?? 128)) {
    return;
  }
  emit("update:modelValue", [...props.modelValue, { key: "", value: "" }]);
}

function removeAt(index: number): void {
  // Reveal state is keyed by row position: shift it with the rows, or removing
  // one row would unmask the secret that slides into its place.
  const shifted = new Set<number>();
  for (const position of revealed.value) {
    if (position < index) {
      shifted.add(position);
    } else if (position > index) {
      shifted.add(position - 1);
    }
  }
  revealed.value = shifted;
  emit(
    "update:modelValue",
    props.modelValue.filter((_, position) => position !== index),
  );
}
</script>

<template>
  <div class="env">
    <p v-if="modelValue.length === 0" class="field-hint">没有环境变量。</p>
    <div v-for="(entry, index) in modelValue" :key="index" class="row entry">
      <input
        class="input mono key"
        type="text"
        spellcheck="false"
        placeholder="KEY"
        :value="entry.key"
        :aria-label="`环境变量名 ${index + 1}`"
        :aria-invalid="isDuplicate(entry)"
        @input="update(index, { key: ($event.target as HTMLInputElement).value })"
      />
      <input
        class="input mono value"
        :type="isMasked(entry, index) ? 'password' : 'text'"
        spellcheck="false"
        placeholder="value"
        autocomplete="off"
        :value="entry.value"
        :aria-label="`环境变量值 ${index + 1}`"
        @input="update(index, { value: ($event.target as HTMLInputElement).value })"
      />
      <button
        v-if="isSensitiveKey(entry.key)"
        type="button"
        class="button button--icon"
        :aria-label="isMasked(entry, index) ? `显示 ${entry.key} 的值` : `隐藏 ${entry.key} 的值`"
        :aria-pressed="!isMasked(entry, index)"
        @click="toggleReveal(index)"
      >
        {{ isMasked(entry, index) ? "显" : "隐" }}
      </button>
      <button
        type="button"
        class="button button--icon"
        :aria-label="`删除环境变量 ${index + 1}`"
        @click="removeAt(index)"
      >
        ×
      </button>
    </div>
    <p v-if="duplicateKeys.size > 0" class="field-error">变量名不能重复（忽略大小写）。</p>
    <button type="button" class="button button--small" @click="add">添加变量</button>
  </div>
</template>

<style scoped>
.env {
  display: grid;
  gap: var(--space-2);
  justify-items: start;
}

.entry {
  width: 100%;
}

.key {
  flex: 0 0 34%;
}

.value {
  flex: 1;
  min-width: 0;
}
</style>
