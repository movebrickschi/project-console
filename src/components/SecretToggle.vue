<script setup lang="ts">
defineProps<{
  shown: boolean;
  revealing?: boolean;
  showLabel: string;
  hideLabel: string;
}>();

defineEmits<{ toggle: [] }>();
</script>

<template>
  <button
    type="button"
    class="secret-toggle"
    :aria-label="shown ? hideLabel : showLabel"
    :aria-pressed="shown"
    :disabled="revealing === true"
    @click="$emit('toggle')"
  >
    <span v-if="revealing" class="button-spinner" aria-hidden="true" />
    <svg
      v-else
      viewBox="0 0 20 20"
      width="16"
      height="16"
      fill="none"
      stroke="currentColor"
      stroke-width="1.6"
      stroke-linecap="round"
      stroke-linejoin="round"
      aria-hidden="true"
    >
      <template v-if="shown">
        <path d="M3.2 16.8 16.8 3.2" />
        <path d="M8.4 8.5a2.2 2.2 0 0 0 3.1 3.1" />
        <path d="M6.2 6.4A8.4 8.4 0 0 0 2.5 10S5.6 16 10 16c1.1 0 2.2-.4 3.2-1" />
        <path d="M13.3 13.1A8.2 8.2 0 0 0 17.5 10S14.4 4 10 4c-.7 0-1.4.2-2.1.5" />
      </template>
      <template v-else>
        <path d="M2.5 10S5.6 4 10 4s7.5 6 7.5 6S14.4 16 10 16 2.5 10 2.5 10Z" />
        <circle cx="10" cy="10" r="2.2" />
      </template>
    </svg>
  </button>
</template>

<style scoped>
.secret-toggle {
  position: absolute;
  top: 50%;
  right: 4px;
  display: grid;
  place-items: center;
  width: 26px;
  height: 26px;
  padding: 0;
  border: none;
  border-radius: var(--radius-sm);
  color: var(--text-muted);
  background: transparent;
  cursor: pointer;
  transform: translateY(-50%);
  transition:
    color var(--transition),
    background var(--transition);
}

.secret-toggle:hover:not(:disabled) {
  color: var(--text-default);
  background: var(--surface-hover);
}

.secret-toggle:disabled {
  cursor: wait;
  opacity: 0.7;
}

.secret-toggle:focus-visible {
  outline-offset: 0;
}
</style>
