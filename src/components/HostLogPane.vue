<script setup lang="ts">
import { nextTick, onBeforeUnmount, ref, watch } from "vue";

const props = defineProps<{
  title: string;
  text: string;
  loading: boolean;
  error: string | null;
  follow: boolean;
}>();

const emit = defineEmits<{
  close: [];
  refresh: [];
  "update:follow": [value: boolean];
}>();

const viewport = ref<HTMLElement | null>(null);
let timer: number | null = null;

watch(
  () => props.follow,
  (on) => {
    stopFollow();
    if (on) {
      timer = window.setInterval(() => emit("refresh"), 2_000);
    }
  },
  { immediate: true },
);

watch(
  () => props.text,
  async () => {
    if (!props.follow) {
      return;
    }
    await nextTick();
    const node = viewport.value;
    if (node) {
      node.scrollTop = node.scrollHeight;
    }
  },
);

onBeforeUnmount(stopFollow);

function stopFollow(): void {
  if (timer !== null) {
    window.clearInterval(timer);
    timer = null;
  }
}
</script>

<template>
  <section class="log-pane" aria-label="实时日志">
    <header class="log-head">
      <strong class="log-title" :title="title">{{ title }}</strong>
      <span class="log-actions">
        <label class="follow">
          跟随
          <input
            type="checkbox"
            :checked="follow"
            @change="emit('update:follow', ($event.target as HTMLInputElement).checked)"
          />
        </label>
        <button type="button" class="button button--small" :disabled="loading" @click="emit('refresh')">
          刷新
        </button>
        <button type="button" class="button button--small" @click="emit('close')">返回</button>
      </span>
    </header>
    <p v-if="error" class="error">{{ error }}</p>
    <pre ref="viewport" class="log-body mono">{{ text || (loading ? "正在读取日志 …" : "暂无日志") }}</pre>
  </section>
</template>

<style scoped>
.log-pane {
  display: grid;
  grid-template-rows: auto auto minmax(0, 1fr);
  min-height: 0;
  flex: 1;
}

.log-head {
  display: flex;
  align-items: flex-start;
  justify-content: space-between;
  gap: var(--space-2);
  margin-bottom: var(--space-2);
}

.log-title {
  min-width: 0;
  overflow-wrap: anywhere;
  font-size: 12px;
}

.log-actions {
  display: flex;
  flex-shrink: 0;
  flex-wrap: wrap;
  justify-content: flex-end;
  gap: var(--space-1);
}

.follow {
  display: flex;
  align-items: center;
  gap: 4px;
  color: var(--text-muted);
  font-size: 11px;
  white-space: nowrap;
}

.log-body {
  margin: 0;
  min-height: 220px;
  max-height: 100%;
  overflow: auto;
  padding: var(--space-2);
  border-radius: var(--radius-sm);
  background: var(--surface-code);
  font-size: 11px;
  line-height: 1.45;
  white-space: pre-wrap;
  overflow-wrap: anywhere;
}

.error {
  color: var(--state-error);
  font-size: 12px;
}
</style>
