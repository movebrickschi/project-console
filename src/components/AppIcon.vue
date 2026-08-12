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
