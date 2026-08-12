<script setup lang="ts">
import { useUiStore } from "../stores/ui";

const ui = useUiStore();
</script>

<template>
  <TransitionGroup tag="div" name="toast" class="toasts" aria-live="polite" aria-atomic="false">
    <article
      v-for="toast in ui.toasts"
      :key="toast.id"
      class="toast card"
      :class="`toast--${toast.kind}`"
      :role="toast.kind === 'error' ? 'alert' : 'status'"
    >
      <div class="toast-body">
        <p class="toast-message">{{ toast.message }}</p>
        <p v-if="toast.detail" class="muted toast-detail">{{ toast.detail }}</p>
      </div>
      <button
        type="button"
        class="button button--ghost button--icon"
        :aria-label="`关闭提示：${toast.message}`"
        @click="ui.dismiss(toast.id)"
      >
        ×
      </button>
    </article>
  </TransitionGroup>
</template>

<style scoped>
.toasts {
  position: fixed;
  right: var(--space-4);
  bottom: var(--space-4);
  z-index: 40;
  display: grid;
  gap: var(--space-2);
  width: min(420px, calc(100vw - 32px));
}

.toast {
  display: flex;
  align-items: flex-start;
  gap: var(--space-2);
  padding: var(--space-3);
  border-left: 3px solid var(--state-info);
  box-shadow: var(--shadow-md);
}

.toast--error {
  border-left-color: var(--state-error);
}

.toast--success {
  border-left-color: var(--state-running);
}

.toast-body {
  flex: 1;
  min-width: 0;
}

.toast-message {
  font-size: 13px;
  font-weight: 600;
  overflow-wrap: anywhere;
}

.toast-detail {
  font-size: 12px;
}

/* Toasts arrive from the edge they live on, so they read as something sliding
   into the room rather than materialising over the work. */
.toast-enter-active {
  transition:
    opacity var(--duration-2) var(--ease-out),
    transform var(--duration-3) var(--ease-spring);
}

.toast-leave-active {
  /* Out of flow, so the stack closes the gap under it in the same beat instead
     of snapping shut once the exit finishes. */
  position: absolute;
  width: 100%;
  transition:
    opacity var(--duration-1) var(--ease-in),
    transform var(--duration-1) var(--ease-in);
}

.toast-enter-from,
.toast-leave-to {
  opacity: 0;
  transform: translateX(20px);
}

.toast-move {
  transition: transform var(--duration-2) var(--ease-out);
}
</style>
