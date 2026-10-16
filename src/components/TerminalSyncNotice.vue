<script setup lang="ts">
/**
 * 终端内的一条可操作提示：回放失败、启动卡住等。贴在终端顶部，不挡输入。
 */
defineProps<{
  message: string;
  actionLabel: string;
  busy?: boolean;
  tone?: "error" | "muted";
}>();

defineEmits<{ action: [] }>();
</script>

<template>
  <div
    class="terminal-notice"
    :class="{ 'terminal-notice--muted': tone === 'muted' }"
    :role="tone === 'muted' ? 'status' : 'alert'"
  >
    <span class="terminal-notice__text">{{ message }}</span>
    <button
      type="button"
      class="button button--small"
      :disabled="busy === true"
      @click="$emit('action')"
    >
      {{ actionLabel }}
    </button>
  </div>
</template>

<style scoped>
.terminal-notice {
  position: absolute;
  top: var(--space-2);
  left: var(--space-3);
  right: var(--space-3);
  z-index: 31;
  display: flex;
  align-items: center;
  gap: var(--space-2);
  padding: var(--space-2) var(--space-3);
  border-radius: var(--radius-sm);
  background: var(--state-error-soft);
  color: var(--state-error);
  font-size: 12px;
}

.terminal-notice--muted {
  background: var(--surface-sunken);
  color: var(--text-muted);
}

.terminal-notice__text {
  min-width: 0;
  flex: 1 1 auto;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
</style>