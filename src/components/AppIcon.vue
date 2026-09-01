<script setup lang="ts">
import type { IconName } from "./types";

defineProps<{ name: IconName }>();
</script>

<template>
  <svg
    class="icon"
    viewBox="0 0 20 20"
    width="18"
    height="18"
    fill="none"
    stroke="currentColor"
    stroke-width="1.5"
    stroke-linecap="round"
    stroke-linejoin="round"
    aria-hidden="true"
    focusable="false"
  >
    <path
      v-if="name === 'projects'"
      d="M2.75 6c0-1.1.9-2 2-2h2.55c.5 0 .98.19 1.35.53l1.3 1.22h5.3c1.1 0 2 .9 2 2v5.75c0 1.1-.9 2-2 2H4.75c-1.1 0-2-.9-2-2z"
    />
    <template v-else-if="name === 'runs'">
      <circle cx="10" cy="10" r="7.25" />
      <path d="M8.4 7.2 13 10l-4.6 2.8z" />
    </template>
    <template v-else-if="name === 'hosts'">
      <rect x="3" y="3.5" width="14" height="5.5" rx="1.5" />
      <rect x="3" y="11" width="14" height="5.5" rx="1.5" />
      <path d="M5.75 6.25h.01M5.75 13.75h.01" stroke-width="2" />
    </template>
    <template v-else-if="name === 'console'">
      <rect x="2.75" y="3.5" width="14.5" height="10" rx="1.75" />
      <path d="M7 16.5h6M10 13.5v3" />
    </template>
    <template v-else-if="name === 'terminal'">
      <rect x="2.75" y="3.75" width="14.5" height="12.5" rx="2" />
      <path d="m6 8 2.5 2.25L6 12.5M10.5 12.5h3.5" />
    </template>
    <template v-else-if="name === 'files'">
      <path
        d="M5.25 2.75h5.9l3.6 3.6v9.9c0 .55-.45 1-1 1h-8.5c-.55 0-1-.45-1-1V3.75c0-.55.45-1 1-1z"
      />
      <path d="M11 2.9v3.6h3.6M7 10.25h6M7 13.25h6" />
    </template>
    <template v-else-if="name === 'settings'">
      <path d="M6 3.5v3.2M6 10.2v6.3M14 3.5v6.3M14 13.2v3.3" />
      <path d="M3.75 8.45h4.5M11.75 11.45h4.5" />
    </template>
    <path v-else-if="name === 'chevron'" d="M12 6 8 10l4 4" />
  </svg>
</template>

<style scoped>
.icon {
  flex: none;
}
</style>
