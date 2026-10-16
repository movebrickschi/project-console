<script setup lang="ts">
import { nextTick, onBeforeUnmount, onMounted, ref, watch } from "vue";
import { useDialogFocus } from "../composables/dialogFocus";

const props = withDefaults(
  defineProps<{
    open: boolean;
    title: string;
    message?: string;
    label?: string;
    confirmLabel?: string;
    cancelLabel?: string;
    placeholder?: string;
    value?: string;
    busy?: boolean;
    validate?: (value: string) => string | null;
  }>(),
  {
    message: "",
    label: "名称",
    confirmLabel: "确定",
    cancelLabel: "取消",
    placeholder: "",
    value: "",
    busy: false,
  },
);

const emit = defineEmits<{ confirm: [value: string]; cancel: [] }>();


const FOCUSABLE_SELECTOR =
  'button:not([disabled]), [href], input:not([disabled]), select:not([disabled]), textarea:not([disabled]), [tabindex]:not([tabindex="-1"])';

function focusablesIn(root: HTMLElement | null): HTMLElement[] {
  if (root === null) {
    return [];
  }
  return [...root.querySelectorAll<HTMLElement>(FOCUSABLE_SELECTOR)].filter(
    (el) => !el.hasAttribute("disabled") && el.tabIndex !== -1,
  );
}

const dialogRoot = ref<HTMLElement | null>(null);
const draft = ref(props.value);
const error = ref<string | null>(null);
const inputEl = ref<HTMLInputElement | null>(null);

function requestCancel(): void {
  if (props.busy) {
    return;
  }
  emit("cancel");
}

function onKeydown(event: KeyboardEvent): void {
  if (!props.open) {
    return;
  }
  if (event.key === "Escape") {
    event.preventDefault();
    event.stopPropagation();
    if (!props.busy) {
      emit("cancel");
    }
    return;
  }
  if (props.busy || event.key !== "Tab") {
    return;
  }
  const items = focusablesIn(dialogRoot.value);
  if (items.length === 0) {
    return;
  }
  const first = items[0];
  const last = items[items.length - 1];
  const active = document.activeElement;
  if (event.shiftKey) {
    if (active === first || (active instanceof Node && !dialogRoot.value?.contains(active))) {
      event.preventDefault();
      last?.focus();
    }
  } else if (active === last || (active instanceof Node && !dialogRoot.value?.contains(active))) {
    event.preventDefault();
    first?.focus();
  }
}

function submit(): void {
  if (props.busy) {
    return;
  }
  const value = draft.value;
  const invalid = props.validate?.(value) ?? null;
  error.value = invalid;
  if (invalid !== null) {
    inputEl.value?.focus();
    return;
  }
  emit("confirm", value.trim());
}

onMounted(() => document.addEventListener("keydown", onKeydown, true));
onBeforeUnmount(() => document.removeEventListener("keydown", onKeydown, true));

watch(
  () => [props.open, props.value] as const,
  async ([open, value]) => {
    if (!open) {
      return;
    }
    draft.value = value;
    error.value = null;
    await nextTick();
    inputEl.value?.focus();
    inputEl.value?.select();
  },
  { immediate: true },
);

// This dialog focuses its own field and traps Tab; also hand focus back to
// the control that opened it.
useDialogFocus({ isOpen: () => props.open, root: dialogRoot, trap: false, initialFocus: false });
</script>

<template>
  <Transition name="dialog">
    <div v-if="open" class="overlay" @click.self="requestCancel">
      <div ref="dialogRoot" class="dialog card" role="dialog" aria-modal="true" :aria-label="title">
        <h2>{{ title }}</h2>
        <p v-if="message !== ''" class="dialog-message">{{ message }}</p>
        <label class="field">
          <span class="field-label">{{ label }}</span>
          <input
            ref="inputEl"
            v-model="draft"
            class="input"
            type="text"
            :placeholder="placeholder"
            :disabled="busy"
            autocomplete="off"
            spellcheck="false"
            @keydown.enter.prevent="submit"
          />
        </label>
        <p v-if="error !== null" class="field-error" role="alert">{{ error }}</p>
        <div class="dialog-actions">
          <button type="button" class="button" :disabled="busy" @click="requestCancel">
            {{ cancelLabel }}
          </button>
          <button type="button" class="button button--primary" :disabled="busy" @click="submit">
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
  width: min(420px, 100%);
  max-height: min(80vh, 640px);
  padding: var(--space-4);
  box-shadow: var(--shadow-lg);
  overflow: auto;
}

.dialog-message {
  font-size: 13px;
  overflow-wrap: anywhere;
  overflow-y: auto;
  max-height: min(40vh, 280px);
}

.field {
  display: grid;
  gap: var(--space-1);
}

.field-label {
  color: var(--text-muted);
  font-size: 12px;
}

.field-error {
  color: var(--state-error);
  font-size: 12px;
}

.dialog-actions {
  display: flex;
  justify-content: flex-end;
  gap: var(--space-2);
}
</style>
