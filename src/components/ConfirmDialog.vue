<script setup lang="ts">
import { onBeforeUnmount, onMounted, ref, watch } from "vue";

const props = withDefaults(
  defineProps<{
    open: boolean;
    title: string;
    message: string;
    detail?: string;
    confirmLabel?: string;
    cancelLabel?: string;
    danger?: boolean;
    busy?: boolean;
  }>(),
  { confirmLabel: "确认", cancelLabel: "取消", danger: false, busy: false },
);

const emit = defineEmits<{ confirm: []; cancel: [] }>();

const confirmButton = ref<HTMLButtonElement | null>(null);
const cancelButton = ref<HTMLButtonElement | null>(null);

function requestCancel(): void {
  if (props.busy) {
    return;
  }
  emit("cancel");
}

function onKeydown(event: KeyboardEvent): void {
  if (!props.open || props.busy) {
    return;
  }
  if (event.key === "Escape") {
    event.preventDefault();
    emit("cancel");
  }
}

onMounted(() => window.addEventListener("keydown", onKeydown));
onBeforeUnmount(() => window.removeEventListener("keydown", onKeydown));

watch(
  () => props.open,
  (open) => {
    if (open) {
      window.setTimeout(() => {
        const target = props.danger ? cancelButton.value : confirmButton.value;
        target?.focus();
      }, 0);
    }
  },
  { immediate: true },
);
</script>

<template>
  <Transition name="dialog">
    <div v-if="open" class="overlay" @click.self="requestCancel">
      <div
        class="dialog card"
        role="dialog"
        aria-modal="true"
        :aria-label="title"
      >
        <h2>{{ title }}</h2>
        <p class="dialog-message">{{ message }}</p>
        <p v-if="detail" class="muted dialog-detail">{{ detail }}</p>
        <div class="dialog-actions">
          <button
            ref="cancelButton"
            type="button"
            class="button"
            :disabled="busy"
            @click="requestCancel"
          >
            {{ cancelLabel }}
          </button>
          <button
            ref="confirmButton"
            type="button"
            class="button"
            :class="danger ? 'button--danger' : 'button--primary'"
            :disabled="busy"
            @click="emit('confirm')"
          >
            {{ busy ? "处理中…" : confirmLabel }}
          </button>
        </div>
      </div>
    </div>
  </Transition>
</template>

<style scoped>
.overlay {
  position: fixed;
  inset: 0;
  z-index: 50;
  display: grid;
  place-items: center;
  padding: var(--space-4);
  background: var(--overlay);
}

.dialog {
  display: grid;
  gap: var(--space-3);
  width: min(460px, 100%);
  max-height: min(80vh, 640px);
  padding: var(--space-4);
  box-shadow: var(--shadow-lg);
  overflow: hidden;
}

.dialog-message {
  font-size: 13px;
  overflow-wrap: anywhere;
  overflow-y: auto;
  max-height: min(50vh, 360px);
}

.dialog-detail {
  font-size: 12px;
  overflow-wrap: anywhere;
  overflow-y: auto;
  max-height: min(30vh, 200px);
}

.dialog-actions {
  display: flex;
  justify-content: flex-end;
  gap: var(--space-2);
}
</style>
