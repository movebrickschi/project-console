<script setup lang="ts">
import type { ComponentPublicInstance } from "vue";

defineOptions({ name: "TerminalFindBar" });

const props = defineProps<{
  inputId: string;
  matchLabel: string;
  hasMatches: boolean;
  assignInput: (el: HTMLInputElement | null) => void;
}>();

const query = defineModel<string>("query", { required: true });

const emit = defineEmits<{
  next: [];
  prev: [];
  close: [];
  keydown: [event: KeyboardEvent];
}>();

function bindInput(el: Element | ComponentPublicInstance | null): void {
  props.assignInput(el instanceof HTMLInputElement ? el : null);
}
</script>

<template>
  <div class="find-bar" role="search">
    <label class="visually-hidden" :for="inputId">在终端中查找</label>
    <input
      :id="inputId"
      :ref="bindInput"
      v-model="query"
      class="input find-input"
      type="search"
      placeholder="查找"
      autocomplete="off"
      @keydown="emit('keydown', $event)"
    />
    <span class="find-count" aria-live="polite">{{ matchLabel }}</span>
    <button
      type="button"
      class="button button--small"
      :disabled="!hasMatches"
      aria-label="上一个匹配"
      @click="emit('prev')"
    >
      上一个
    </button>
    <button
      type="button"
      class="button button--small"
      :disabled="!hasMatches"
      aria-label="下一个匹配"
      @click="emit('next')"
    >
      下一个
    </button>
    <button type="button" class="button button--small" aria-label="关闭查找" @click="emit('close')">
      关闭
    </button>
  </div>
</template>

<style scoped>
.find-bar {
  position: absolute;
  top: var(--space-2);
  right: var(--space-2);
  z-index: 40;
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--space-1);
  max-width: calc(100% - var(--space-3) * 2);
  padding: var(--space-1);
  border-radius: var(--radius-sm);
  background: var(--surface-raised);
  box-shadow: var(--shadow-md);
}

.find-input {
  width: 160px;
  min-height: 26px;
  padding: 3px var(--space-2);
  font-size: 12px;
}

.find-count {
  min-width: 4.5em;
  color: var(--text-muted);
  font-size: 11px;
  white-space: nowrap;
}
</style>
