<script setup lang="ts">
import { computed } from "vue";

import { zmodemProgressLabel, type ZmodemProgress } from "../composables/terminalZmodem";

defineOptions({ name: "TerminalZmodemBar" });

const props = defineProps<{ progress: ZmodemProgress }>();

const emit = defineEmits<{
  cancel: [];
}>();

const label = computed(() => zmodemProgressLabel(props.progress));
const percent = computed(() => {
  const total = props.progress.totalBytes;
  if (total === null || total <= 0) {
    return null;
  }
  return Math.min(100, Math.round((props.progress.transferredBytes / total) * 100));
});
</script>

<template>
  <div class="zmodem-bar" role="status">
    <span class="zmodem-label">{{ label }}</span>
    <span v-if="percent !== null" class="zmodem-percent">{{ percent }}%</span>
    <button type="button" class="button button--small" @click="emit('cancel')">取消</button>
  </div>
</template>

<style scoped>
.zmodem-bar {
  position: absolute;
  top: var(--space-2);
  left: var(--space-2);
  z-index: 40;
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--space-1);
  max-width: calc(100% - var(--space-3) * 2);
  padding: var(--space-1) var(--space-2);
  border-radius: var(--radius-sm);
  background: var(--surface-raised);
  box-shadow: var(--shadow-md);
}

.zmodem-label {
  max-width: 28rem;
  overflow: hidden;
  color: var(--text-default);
  font-size: 12px;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.zmodem-percent {
  color: var(--text-muted);
  font-size: 11px;
  font-variant-numeric: tabular-nums;
}
</style>
