<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from "vue";

import { useTerminalCompleteStore } from "../stores/terminalComplete";
import { placePopup, type CompleteItem, type PopupAnchor } from "../utils/commandComplete";

defineOptions({ name: "TerminalCompletePopup" });

const props = defineProps<{
  items: CompleteItem[];
  selected: number;
  cursor: { x: number; y: number; cellHeight: number };
  hostSize: { width: number; height: number };
  settingsOpen: boolean;
}>();

const emit = defineEmits<{
  accept: [item: CompleteItem];
  hover: [index: number];
  "toggle-settings": [];
}>();

const complete = useTerminalCompleteStore();
const root = ref<HTMLElement | null>(null);
const listEl = ref<HTMLElement | null>(null);
const box = ref({ width: 360, height: 240 });
let observer: ResizeObserver | null = null;

const anchor = computed((): PopupAnchor =>
  placePopup({
    cursorX: props.cursor.x,
    cursorY: props.cursor.y,
    cellHeight: props.cursor.cellHeight,
    hostWidth: props.hostSize.width,
    hostHeight: props.hostSize.height,
    popupWidth: box.value.width,
    popupHeight: box.value.height,
  }),
);

const style = computed(() => ({
  left: `${anchor.value.left}px`,
  top: `${anchor.value.top}px`,
}));

const active = computed(() => props.items[props.selected] ?? null);
const description = computed(() => active.value?.description.trim() || "暂无说明");

function measure(): void {
  const el = root.value;
  if (el === null) {
    return;
  }
  box.value = { width: el.offsetWidth, height: el.offsetHeight };
}

function iconFor(item: CompleteItem): "doc" | "flag" | "file" | "path" {
  if (item.kind === "flag") {
    return "flag";
  }
  if (item.kind === "path") {
    return item.isDir === true ? "path" : "file";
  }
  return "doc";
}

watch(
  () => props.selected,
  async () => {
    await nextTick();
    const option = listEl.value?.querySelector<HTMLElement>("[aria-selected='true']");
    option?.scrollIntoView({ block: "nearest" });
  },
);

onMounted(() => {
  measure();
  if (root.value !== null) {
    observer = new ResizeObserver(() => measure());
    observer.observe(root.value);
  }
});

onBeforeUnmount(() => {
  observer?.disconnect();
});
</script>

<template>
  <div
    ref="root"
    class="popup"
    :class="{ 'popup--above': anchor.placement === 'above' }"
    :style="style"
    role="listbox"
    aria-label="命令补全"
    @mousedown.prevent
  >
    <ul ref="listEl" class="list">
      <li v-for="(item, index) in items" :key="item.id">
        <button
          type="button"
          class="row"
          :class="{ 'row--active': index === selected }"
          role="option"
          :aria-selected="index === selected"
          @mouseenter="emit('hover', index)"
          @click="emit('accept', item)"
        >
          <span class="glyph" :class="`glyph--${iconFor(item)}`" aria-hidden="true">
            <svg v-if="iconFor(item) === 'doc' || iconFor(item) === 'file'" viewBox="0 0 16 16">
              <path
                d="M4.2 2.4h5.1L12 5.1v8.5H4.2z"
                fill="currentColor"
                opacity="0.22"
              />
              <path
                d="M4.2 2.4h5.1L12 5.1v8.5H4.2zM9.3 2.6v2.7H12"
                fill="none"
                stroke="currentColor"
                stroke-width="1.2"
                stroke-linejoin="round"
              />
            </svg>
            <svg v-else-if="iconFor(item) === 'flag'" viewBox="0 0 16 16">
              <path
                d="M4.2 8.2a2.2 2.2 0 0 1 2.1-2.2h.6M11.8 7.8a2.2 2.2 0 0 1-2.1 2.2h-.6"
                fill="none"
                stroke="currentColor"
                stroke-width="1.3"
                stroke-linecap="round"
              />
              <path
                d="M6.6 6a2.2 2.2 0 0 1 2.8 0M6.6 10a2.2 2.2 0 0 0 2.8 0"
                fill="none"
                stroke="currentColor"
                stroke-width="1.3"
                stroke-linecap="round"
              />
            </svg>
            <svg v-else viewBox="0 0 16 16">
              <path
                d="M3.2 4.6h4.1l1.2 1.3h4.3v6.5H3.2z"
                fill="currentColor"
                opacity="0.2"
              />
              <path
                d="M3.2 4.6h4.1l1.2 1.3h4.3v6.5H3.2z"
                fill="none"
                stroke="currentColor"
                stroke-width="1.2"
                stroke-linejoin="round"
              />
            </svg>
          </span>
          <span class="label">{{ item.label }}</span>
        </button>
      </li>
    </ul>

    <footer class="foot">
      <p class="desc">{{ description }}</p>
      <div class="meta">
        <span>↑/↓ 选择 · Tab 接受 · Esc 关闭</span>
        <button
          type="button"
          class="gear"
          :aria-expanded="settingsOpen"
          aria-label="补全设置"
          @click="emit('toggle-settings')"
        >
          <svg viewBox="0 0 16 16" aria-hidden="true">
            <circle cx="8" cy="8" r="2.1" fill="none" stroke="currentColor" stroke-width="1.3" />
            <path
              d="M8 2.4v1.3M8 12.3v1.3M2.4 8h1.3M12.3 8h1.3M4 4l.9.9M11.1 11.1l.9.9M4 12l.9-.9M11.1 4.9l.9-.9"
              fill="none"
              stroke="currentColor"
              stroke-width="1.3"
              stroke-linecap="round"
            />
          </svg>
        </button>
      </div>
    </footer>

    <div v-if="settingsOpen" class="sheet" @click.stop>
      <label class="check">
        <input v-model="complete.settings.enabled" type="checkbox" />
        输入时显示补全
      </label>
      <label class="check">
        <input v-model="complete.settings.history" type="checkbox" :disabled="!complete.settings.enabled" />
        历史命令
      </label>
      <label class="check">
        <input v-model="complete.settings.flags" type="checkbox" :disabled="!complete.settings.enabled" />
        选项与子命令
      </label>
      <label class="check">
        <input v-model="complete.settings.paths" type="checkbox" :disabled="!complete.settings.enabled" />
        远程路径
      </label>
    </div>
  </div>
</template>

<style scoped>
.popup {
  position: absolute;
  z-index: 30;
  display: grid;
  grid-template-rows: minmax(0, 1fr) auto;
  width: min(420px, calc(100% - 16px));
  max-height: min(340px, calc(100% - 16px));
  overflow: hidden;
  padding: 4px 0 0;
  color: var(--xt-fg, var(--text-default));
  background: color-mix(in srgb, var(--xt-bg, #14181e) 86%, #fff 14%);
  border: 1px solid color-mix(in srgb, var(--xt-fg, #fff) 12%, transparent);
  border-radius: 10px;
  box-shadow: 0 18px 40px rgba(0, 0, 0, 0.32), 0 0 0 1px rgba(0, 0, 0, 0.2);
  backdrop-filter: blur(14px);
  transform-origin: top left;
  animation: rise var(--duration-2) var(--ease-spring);
}

.popup--above {
  transform-origin: bottom left;
}

.list {
  margin: 0;
  padding: 2px 0;
  list-style: none;
  overflow: auto;
  scrollbar-width: thin;
}

.row {
  display: flex;
  align-items: center;
  gap: 8px;
  width: 100%;
  min-height: 30px;
  padding: 0 10px;
  border: 0;
  background: transparent;
  color: inherit;
  cursor: pointer;
  text-align: left;
}

.row--active,
.row:hover {
  background: color-mix(in srgb, var(--xt-fg, #fff) 10%, transparent);
}

.glyph {
  display: grid;
  place-items: center;
  flex: none;
  width: 18px;
  height: 18px;
}

.glyph svg {
  width: 16px;
  height: 16px;
}

.glyph--doc {
  color: #e38b3a;
}

.glyph--flag {
  color: color-mix(in srgb, var(--xt-fg, #d5dbe6) 80%, transparent);
}

.glyph--path,
.glyph--file {
  color: #6aa7e8;
}

.label {
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  font-family: var(--font-mono);
  font-size: 12px;
}

.foot {
  display: grid;
  gap: 4px;
  padding: 8px 10px 8px;
  border-top: 1px solid color-mix(in srgb, var(--xt-fg, #fff) 10%, transparent);
  background: color-mix(in srgb, var(--xt-bg, #14181e) 55%, transparent);
}

.desc {
  color: var(--xt-fg, inherit);
  font-size: 12px;
  line-height: 1.4;
  opacity: 0.78;
}

.meta {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  color: color-mix(in srgb, var(--xt-fg, #fff) 55%, transparent);
  font-size: 11px;
}

.gear {
  display: grid;
  place-items: center;
  width: 22px;
  height: 22px;
  padding: 0;
  border: 0;
  border-radius: 6px;
  background: transparent;
  color: inherit;
  cursor: pointer;
}

.gear:hover,
.gear[aria-expanded="true"] {
  background: color-mix(in srgb, var(--xt-fg, #fff) 10%, transparent);
  color: var(--xt-fg, inherit);
}

.gear svg {
  width: 14px;
  height: 14px;
}

.sheet {
  display: grid;
  gap: 6px;
  padding: 8px 10px 10px;
  border-top: 1px solid color-mix(in srgb, var(--xt-fg, #fff) 10%, transparent);
}

.check {
  display: inline-flex;
  align-items: center;
  gap: 8px;
  font-size: 12px;
  cursor: pointer;
}

@keyframes rise {
  from {
    opacity: 0;
    transform: translateY(-4px) scale(0.98);
  }
  to {
    opacity: 1;
    transform: none;
  }
}
</style>
