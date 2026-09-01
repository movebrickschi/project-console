<script setup lang="ts">
defineProps<{
  title: string;
  description?: string;
}>();
</script>

<template>
  <div class="empty enters">
    <h3>{{ title }}</h3>
    <p v-if="description" class="muted">{{ description }}</p>
    <slot />
  </div>
</template>

<style scoped>
.empty {
  display: grid;
  justify-items: center;
  align-items: center;
  align-content: center;
  /* Parent views are often a full-height 1fr track. Without this, extra
     space is poured into every row and a slotted button becomes a pillar. */
  grid-auto-rows: min-content;
  gap: var(--space-2);
  padding: var(--space-6) var(--space-4);
  border: none;
  border-radius: var(--radius-md);
  background: var(--surface-raised);
  box-shadow: var(--shadow-sm);
  text-align: center;
}

.empty :deep(.button) {
  justify-self: center;
  width: auto;
}
</style>
