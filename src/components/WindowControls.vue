<script setup lang="ts">
import { onBeforeUnmount, onMounted, ref } from "vue";

import {
  closeWindow,
  isWindowMaximized,
  minimizeWindow,
  onWindowResized,
  toggleMaximizeWindow,
} from "../api/desktopWindow";

const maximized = ref(false);
let stopResize: (() => void) | null = null;

async function refreshMaximized(): Promise<void> {
  maximized.value = await isWindowMaximized();
}

async function onMinimize(): Promise<void> {
  await minimizeWindow();
}

async function onToggleMaximize(): Promise<void> {
  await toggleMaximizeWindow();
  await refreshMaximized();
}

async function onClose(): Promise<void> {
  await closeWindow();
}

onMounted(async () => {
  await refreshMaximized();
  stopResize = await onWindowResized(() => {
    void refreshMaximized();
  });
});

onBeforeUnmount(() => {
  stopResize?.();
});
</script>

<template>
  <div class="window-controls" role="group" aria-label="窗口">
    <button
      type="button"
      class="window-control"
      aria-label="最小化"
      title="最小化"
      @click.stop="onMinimize"
    >
      <svg viewBox="0 0 10 10" aria-hidden="true">
        <path d="M1 5h8" />
      </svg>
    </button>
    <button
      type="button"
      class="window-control"
      :aria-label="maximized ? '还原' : '最大化'"
      :title="maximized ? '还原' : '最大化'"
      @click.stop="onToggleMaximize"
    >
      <svg v-if="maximized" viewBox="0 0 10 10" aria-hidden="true">
        <path d="M3 3h5v5H3z" />
        <path d="M2 5V2h5" />
      </svg>
      <svg v-else viewBox="0 0 10 10" aria-hidden="true">
        <path d="M2 2h6v6H2z" />
      </svg>
    </button>
    <button
      type="button"
      class="window-control window-control--close"
      aria-label="关闭"
      title="关闭"
      @click.stop="onClose"
    >
      <svg viewBox="0 0 10 10" aria-hidden="true">
        <path d="M2 2l6 6M8 2l-6 6" />
      </svg>
    </button>
  </div>
</template>

<style scoped>
.window-controls {
  display: flex;
  flex: none;
  align-self: stretch;
  margin-right: -1px;
  -webkit-app-region: no-drag;
}

.window-control {
  display: grid;
  place-items: center;
  width: 46px;
  height: 100%;
  border: none;
  border-radius: 0;
  background: transparent;
  color: var(--text-muted);
  cursor: pointer;
  -webkit-app-region: no-drag;
  transition:
    color var(--transition),
    background var(--transition);
}

.window-control svg {
  width: 10px;
  height: 10px;
  fill: none;
  stroke: currentColor;
  stroke-width: 1.2;
  stroke-linecap: round;
  stroke-linejoin: round;
}

.window-control:hover {
  color: var(--text-strong);
  background: var(--surface-hover);
}

.window-control--close:hover {
  color: var(--text-inverse);
  background: var(--state-error);
}
</style>
