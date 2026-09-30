<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, ref, useAttrs, useId, watch } from "vue";

defineOptions({ inheritAttrs: false });

/**
 * Themed single-select that replaces native `<select class="select">`.
 *
 * Native option popups ignore our surface tokens (and look wrong in dark UI).
 * This trigger keeps the `.select` look; the panel reuses menu surface tokens
 * with accent hover/selected states, Esc/arrow/Enter keys, and listbox roles.
 */
export interface SelectOption {
  value: string;
  label: string;
  disabled?: boolean;
}

const props = withDefaults(
  defineProps<{
    modelValue: string;
    options: SelectOption[];
    id?: string;
    disabled?: boolean;
    invalid?: boolean;
  }>(),
  {
    disabled: false,
    invalid: false,
  },
);

const emit = defineEmits<{
  "update:modelValue": [value: string];
  change: [value: string];
}>();

const attrs = useAttrs();
const rootClass = computed(() => attrs.class);
const triggerAttrs = computed(() => {
  const rest: Record<string, unknown> = {};
  for (const [key, value] of Object.entries(attrs)) {
    if (key !== "class") {
      rest[key] = value;
    }
  }
  return rest;
});

const open = ref(false);
const root = ref<HTMLElement | null>(null);
const trigger = ref<HTMLButtonElement | null>(null);
const panel = ref<HTMLElement | null>(null);
const activeIndex = ref(-1);

const listboxId = useId();

const selected = computed(
  () => props.options.find((option) => option.value === props.modelValue) ?? null,
);

const selectedLabel = computed(() => selected.value?.label ?? "");

function enabledIndexes(): number[] {
  return props.options
    .map((option, index) => (option.disabled === true ? -1 : index))
    .filter((index) => index >= 0);
}

function optionId(index: number): string {
  return `${listboxId}-opt-${index}`;
}

function close(returnFocus = false): void {
  if (!open.value) {
    return;
  }
  open.value = false;
  detach();
  if (returnFocus) {
    trigger.value?.focus();
  }
}

async function openMenu(focusIndex?: number): Promise<void> {
  if (props.disabled || open.value) {
    return;
  }
  const enabled = enabledIndexes();
  if (enabled.length === 0) {
    return;
  }
  const selectedIdx = props.options.findIndex((option) => option.value === props.modelValue);
  const initial =
    focusIndex !== undefined && enabled.includes(focusIndex)
      ? focusIndex
      : enabled.includes(selectedIdx)
        ? selectedIdx
        : (enabled[0] ?? 0);
  open.value = true;
  activeIndex.value = initial;
  attach();
  await nextTick();
  panel.value?.focus({ preventScroll: true });
  scrollActiveIntoView();
}

async function toggle(): Promise<void> {
  if (open.value) {
    close(true);
    return;
  }
  await openMenu();
}

function pick(index: number): void {
  const option = props.options[index];
  if (option === undefined || option.disabled === true) {
    return;
  }
  if (option.value !== props.modelValue) {
    emit("update:modelValue", option.value);
    emit("change", option.value);
  }
  close(true);
}

function moveActive(step: number): void {
  const enabled = enabledIndexes();
  if (enabled.length === 0) {
    return;
  }
  const currentPos = enabled.indexOf(activeIndex.value);
  const nextPos =
    currentPos === -1
      ? step > 0
        ? 0
        : enabled.length - 1
      : (currentPos + step + enabled.length) % enabled.length;
  activeIndex.value = enabled[nextPos] ?? enabled[0] ?? 0;
  scrollActiveIntoView();
}

function scrollActiveIntoView(): void {
  const node = panel.value?.querySelector<HTMLElement>(`#${CSS.escape(optionId(activeIndex.value))}`);
  node?.scrollIntoView({ block: "nearest" });
}

function onPointerDown(event: Event): void {
  if (root.value?.contains(event.target as Node) !== true) {
    close();
  }
}

function onDocKeydown(event: KeyboardEvent): void {
  if (!open.value) {
    return;
  }
  if (event.key === "Escape") {
    event.preventDefault();
    event.stopPropagation();
    close(true);
    return;
  }
  if (event.key === "ArrowDown") {
    event.preventDefault();
    event.stopPropagation();
    moveActive(1);
    return;
  }
  if (event.key === "ArrowUp") {
    event.preventDefault();
    event.stopPropagation();
    moveActive(-1);
    return;
  }
  if (event.key === "Home") {
    event.preventDefault();
    event.stopPropagation();
    const enabled = enabledIndexes();
    activeIndex.value = enabled[0] ?? 0;
    scrollActiveIntoView();
    return;
  }
  if (event.key === "End") {
    event.preventDefault();
    event.stopPropagation();
    const enabled = enabledIndexes();
    activeIndex.value = enabled[enabled.length - 1] ?? 0;
    scrollActiveIntoView();
    return;
  }
  if (event.key === "Enter" || event.key === " ") {
    event.preventDefault();
    event.stopPropagation();
    if (activeIndex.value >= 0) {
      pick(activeIndex.value);
    }
  }
}

function onTriggerKeydown(event: KeyboardEvent): void {
  if (props.disabled) {
    return;
  }
  if (event.key === "ArrowDown" || event.key === "ArrowUp") {
    event.preventDefault();
    void openMenu();
    return;
  }
  if (event.key === "Enter" || event.key === " ") {
    // Button already toggles on click; Space/Enter synthesize click in some
    // browsers. Prevent scrolling on Space when we handle open ourselves.
    if (event.key === " ") {
      event.preventDefault();
      void toggle();
    }
  }
}

function attach(): void {
  document.addEventListener("pointerdown", onPointerDown, true);
  document.addEventListener("keydown", onDocKeydown, true);
}

function detach(): void {
  document.removeEventListener("pointerdown", onPointerDown, true);
  document.removeEventListener("keydown", onDocKeydown, true);
}

watch(
  () => props.disabled,
  (disabled) => {
    if (disabled) {
      close();
    }
  },
);

onBeforeUnmount(detach);

defineExpose({
  open: openMenu,
  close,
});
</script>

<template>
  <div ref="root" class="select-menu" :class="rootClass">
    <button
      :id="id"
      ref="trigger"
      type="button"
      class="select select-menu__trigger"
      v-bind="triggerAttrs"
      :disabled="disabled"
      :aria-invalid="invalid ? true : undefined"
      :aria-expanded="open"
      aria-haspopup="listbox"
      :aria-controls="listboxId"
      :aria-activedescendant="open && activeIndex >= 0 ? optionId(activeIndex) : undefined"
      :data-value="modelValue"
      @click="toggle"
      @keydown="onTriggerKeydown"
    >
      <span class="select-menu__label truncate">{{ selectedLabel }}</span>
      <span class="select-menu__caret" aria-hidden="true" />
    </button>

    <Transition name="select-menu">
      <div
        v-if="open"
        :id="listboxId"
        ref="panel"
        class="select-menu__panel"
        role="listbox"
        tabindex="-1"
        :aria-activedescendant="activeIndex >= 0 ? optionId(activeIndex) : undefined"
      >
        <div
          v-for="(option, index) in options"
          :id="optionId(index)"
          :key="option.value"
          class="select-menu__option"
          role="option"
          :data-value="option.value"
          :aria-selected="option.value === modelValue"
          :aria-disabled="option.disabled === true ? true : undefined"
          :class="{
            'select-menu__option--active': index === activeIndex,
            'select-menu__option--selected': option.value === modelValue,
            'select-menu__option--disabled': option.disabled === true,
          }"
          @pointerenter="option.disabled !== true && (activeIndex = index)"
          @click="pick(index)"
        >
          <span class="select-menu__option-label truncate">{{ option.label }}</span>
          <span v-if="option.value === modelValue" class="select-menu__check" aria-hidden="true">✓</span>
        </div>
      </div>
    </Transition>
  </div>
</template>

<style scoped>
.select-menu {
  position: relative;
  display: inline-flex;
  width: 100%;
  min-width: 0;
  vertical-align: top;
}

.select-menu__trigger {
  display: inline-flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--space-2);
  width: 100%;
  font: inherit;
  text-align: left;
  cursor: pointer;
}

.select-menu__trigger:disabled {
  cursor: not-allowed;
  opacity: 0.55;
}

.select-menu__label {
  flex: 1;
  min-width: 0;
}

.select-menu__caret {
  flex: none;
  width: 0;
  height: 0;
  border-left: 4px solid transparent;
  border-right: 4px solid transparent;
  border-top: 5px solid var(--text-muted);
  transition: transform var(--transition);
}

.select-menu__trigger[aria-expanded="true"] .select-menu__caret {
  transform: rotate(180deg);
}

.select-menu__panel {
  position: absolute;
  top: calc(100% + var(--space-1));
  left: 0;
  z-index: 30;
  display: grid;
  gap: 1px;
  min-width: 100%;
  max-width: min(360px, 90vw);
  max-height: min(280px, 50vh);
  overflow: auto;
  padding: var(--space-1);
  border: none;
  border-radius: var(--radius-md);
  background: var(--surface-raised);
  box-shadow: var(--shadow-md);
  outline: none;
}

.select-menu__option {
  display: flex;
  align-items: center;
  gap: var(--space-2);
  min-height: 30px;
  padding: 0 var(--space-2);
  border-radius: var(--radius-sm);
  color: var(--text-default);
  font-size: 12px;
  font-weight: 600;
  text-align: left;
  cursor: pointer;
  transition: background var(--transition), color var(--transition);
}

.select-menu__option-label {
  flex: 1;
  min-width: 0;
}

.select-menu__option--active:not(.select-menu__option--disabled) {
  background: var(--surface-hover);
}

.select-menu__option--selected {
  color: var(--accent);
  background: var(--accent-soft);
}

.select-menu__option--selected.select-menu__option--active {
  background: var(--accent-soft);
}

.select-menu__option--disabled {
  cursor: not-allowed;
  opacity: 0.45;
}

.select-menu__check {
  flex: none;
  color: var(--accent);
  font-size: 12px;
  font-weight: 700;
}

.select-menu-enter-active {
  transition:
    opacity var(--duration-2) var(--ease-out),
    transform var(--duration-2) var(--ease-out);
}

.select-menu-leave-active {
  transition:
    opacity var(--duration-1) var(--ease-in),
    transform var(--duration-1) var(--ease-in);
}

.select-menu-enter-from,
.select-menu-leave-to {
  opacity: 0;
  transform: translateY(-4px);
}
</style>