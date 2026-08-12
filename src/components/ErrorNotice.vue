<script setup lang="ts">
import type { DaemonError } from "../api/errors";

defineProps<{
  error: DaemonError;
  retryLabel?: string;
}>();

const emit = defineEmits<{ retry: [] }>();
</script>

<template>
  <div class="notice enters" role="alert">
    <div class="notice-body">
      <p class="notice-message">{{ error.message }}</p>
      <p class="muted notice-code">错误码 {{ error.code }}</p>
    </div>
    <button type="button" class="button button--small" @click="emit('retry')">
      {{ retryLabel ?? "重试" }}
    </button>
  </div>
</template>

<style scoped>
.notice {
  display: flex;
  align-items: center;
  gap: var(--space-3);
  padding: var(--space-3);
  border: 1px solid var(--state-error);
  border-radius: var(--radius-md);
  background: var(--state-error-soft);
}

.notice-body {
  flex: 1;
  min-width: 0;
}

.notice-message {
  color: var(--state-error);
  font-size: 13px;
  font-weight: 600;
  overflow-wrap: anywhere;
}

.notice-code {
  font-size: 12px;
}
</style>
