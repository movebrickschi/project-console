<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, reactive, ref, watch } from "vue";
import { useDialogFocus } from "../composables/dialogFocus";

import type { SftpEntry } from "../api/generated";
import {
  defaultPermissionBits,
  formatModeOctal,
  parsePermissionString,
  permissionBitsToMode,
  type UnixPermissionBits,
} from "../utils/sftpPermissions";

const props = defineProps<{
  open: boolean;
  entry: SftpEntry | null;
  busy?: boolean;
}>();

const emit = defineEmits<{ confirm: [mode: number]; cancel: [] }>();

const bits = reactive<UnixPermissionBits>(defaultPermissionBits(false));

const octal = computed(() => formatModeOctal(permissionBitsToMode(bits)));

const rows = [
  { key: "owner" as const, label: "所有者" },
  { key: "group" as const, label: "组" },
  { key: "other" as const, label: "其他" },
];

function applyFrom(entry: SftpEntry | null): void {
  const next =
    entry === null
      ? defaultPermissionBits(false)
      : entry.permissions.length >= 10
        ? parsePermissionString(entry.permissions)
        : defaultPermissionBits(entry.isDir);
  bits.owner = { ...next.owner };
  bits.group = { ...next.group };
  bits.other = { ...next.other };
  bits.setuid = next.setuid;
  bits.setgid = next.setgid;
  bits.sticky = next.sticky;
}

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
      requestCancel();
    }
  }
}

onMounted(() => document.addEventListener("keydown", onKeydown, true));
onBeforeUnmount(() => document.removeEventListener("keydown", onKeydown, true));

watch(
  () => [props.open, props.entry] as const,
  ([open]) => {
    if (open) {
      applyFrom(props.entry);
    }
  },
);

const focusRoot = ref<HTMLElement | null>(null);
// Move focus in on open, keep Tab inside, and hand focus back on close, so
// keys stop reaching the terminal underneath.
useDialogFocus({ isOpen: () => props.open && props.entry !== null, root: focusRoot });
</script>

<template>
  <Transition name="dialog">
    <div v-if="open && entry !== null" class="overlay" @click.self="requestCancel">
      <div
        ref="focusRoot"
        class="dialog card"
        role="dialog"
        aria-modal="true"
        :aria-label="`「${entry.name}」的权限`"
      >
        <h2>文件权限</h2>
        <p class="dialog-message">{{ entry.path }}</p>
        <table class="perm-table">
          <thead>
            <tr>
              <th></th>
              <th>读</th>
              <th>写</th>
              <th>执行</th>
            </tr>
          </thead>
          <tbody>
            <tr v-for="row in rows" :key="row.key">
              <th>{{ row.label }}</th>
              <td>
                <input v-model="bits[row.key].r" type="checkbox" :aria-label="`${row.label}读`" />
              </td>
              <td>
                <input v-model="bits[row.key].w" type="checkbox" :aria-label="`${row.label}写`" />
              </td>
              <td>
                <input v-model="bits[row.key].x" type="checkbox" :aria-label="`${row.label}执行`" />
              </td>
            </tr>
          </tbody>
        </table>
        <p class="muted mode-line">模式 {{ octal }}</p>
        <div class="dialog-actions">
          <button type="button" class="button" :disabled="busy" @click="requestCancel">取消</button>
          <button
            type="button"
            class="button button--primary"
            :disabled="busy"
            @click="emit('confirm', permissionBitsToMode(bits))"
          >
            {{ busy ? "处理中…" : "确定" }}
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
  width: min(360px, 100%);
  padding: var(--space-4);
  box-shadow: var(--shadow-lg);
}

.dialog-message {
  font-size: 12px;
  overflow-wrap: anywhere;
}

.perm-table {
  width: 100%;
  border-collapse: collapse;
  font-size: 12px;
}

.perm-table th,
.perm-table td {
  padding: var(--space-1) var(--space-2);
  text-align: center;
}

.perm-table tbody th {
  text-align: left;
  font-weight: 600;
}

.mode-line {
  font-family: var(--font-mono);
  font-size: 12px;
}

.dialog-actions {
  display: flex;
  justify-content: flex-end;
  gap: var(--space-2);
}
</style>
