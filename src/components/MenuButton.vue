<script setup lang="ts">
import { nextTick, onBeforeUnmount, ref } from "vue";

/**
 * An overflow menu for the actions a row has but rarely needs.
 *
 * A project card carries seven actions; showing them all turns every row into
 * a wall of buttons and puts the destructive one a mis-click away from the
 * routine ones. The two everyday actions stay outside, the rest live here.
 */
defineProps<{ label: string }>();
const emit = defineEmits<{ toggle: [boolean] }>();

const open = ref(false);
const root = ref<HTMLElement | null>(null);
const trigger = ref<HTMLButtonElement | null>(null);
const panel = ref<HTMLElement | null>(null);

function entries(): HTMLElement[] {
  return [...(panel.value?.querySelectorAll<HTMLElement>("[role='menuitem']") ?? [])];
}

function close(returnFocus = false): void {
  if (!open.value) {
    return;
  }
  open.value = false;
  emit("toggle", false);
  detach();
  if (returnFocus) {
    trigger.value?.focus();
  }
}

async function toggle(): Promise<void> {
  if (open.value) {
    close(true);
    return;
  }
  open.value = true;
  emit("toggle", true);
  attach();
  await nextTick();
  entries()[0]?.focus();
}

function onPointerDown(event: Event): void {
  if (root.value?.contains(event.target as Node) !== true) {
    close();
  }
}

function onKeydown(event: KeyboardEvent): void {
  if (event.key === "Escape") {
    event.stopPropagation();
    close(true);
    return;
  }
  if (event.key !== "ArrowDown" && event.key !== "ArrowUp") {
    return;
  }
  const items = entries();
  if (items.length === 0) {
    return;
  }
  event.preventDefault();
  const step = event.key === "ArrowDown" ? 1 : -1;
  const current = items.indexOf(document.activeElement as HTMLElement);
  const next =
    current === -1
      ? step === 1
        ? 0
        : items.length - 1
      : (current + step + items.length) % items.length;
  items[next]?.focus();
}

function attach(): void {
  document.addEventListener("pointerdown", onPointerDown, true);
  document.addEventListener("keydown", onKeydown, true);
}

function detach(): void {
  document.removeEventListener("pointerdown", onPointerDown, true);
  document.removeEventListener("keydown", onKeydown, true);
}

onBeforeUnmount(detach);
</script>

<template>
  <div ref="root" class="menu-button">
    <button
      ref="trigger"
      type="button"
      class="button button--small button--icon"
      :aria-label="label"
      :title="label"
      aria-haspopup="menu"
      :aria-expanded="open"
      @click="toggle"
    >
      <span aria-hidden="true">⋯</span>
    </button>
    <Transition name="menu">
      <!-- Every choice dismisses the menu, so no item has to remember to. -->
      <div v-if="open" ref="panel" class="menu-panel" role="menu" @click="close(true)">
        <slot />
      </div>
    </Transition>
  </div>
</template>

<style scoped>
.menu-button {
  position: relative;
  display: inline-flex;
}

.menu-panel {
  position: absolute;
  top: calc(100% + var(--space-1));
  right: 0;
  z-index: 20;
  display: grid;
  min-width: 132px;
  padding: var(--space-1);
  border: 1px solid var(--line-soft);
  border-radius: var(--radius-md);
  background: var(--surface-raised);
  box-shadow: var(--shadow-md);
}

/* Small panel, small distance: it drops the same 4px it will retreat by. */
.menu-enter-active {
  transition:
    opacity var(--duration-2) var(--ease-out),
    transform var(--duration-2) var(--ease-out);
}

.menu-leave-active {
  transition:
    opacity var(--duration-1) var(--ease-in),
    transform var(--duration-1) var(--ease-in);
}

.menu-enter-from,
.menu-leave-to {
  opacity: 0;
  transform: translateY(-4px);
}
</style>
