<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from "vue";

import { readCssVar } from "../composables/xtermPalette";
import { useTerminalPaletteStore } from "../stores/terminalPalette";
import { useUiStore } from "../stores/ui";
import { ansiColor, paintLogText, type LogPaintSegment } from "../utils/logColorize";
import { resolvePalette } from "../utils/terminalPalette";
import { findTextMatches } from "../utils/textSearch";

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

const palettes = useTerminalPaletteStore();
const ui = useUiStore();
const viewport = ref<HTMLElement | null>(null);
const findInput = ref<HTMLInputElement | null>(null);
const findOpen = ref(false);
const findQuery = ref("");
const currentIndex = ref(0);
let timer: number | null = null;

const palette = computed(() =>
  resolvePalette(palettes.settingsOf("remote"), {
    cssVar: readCssVar,
    appTheme: ui.resolvedTheme,
  }),
);

const matches = computed(() => findTextMatches(props.text, findQuery.value));
const segments = computed(() =>
  paintLogText(props.text, matches.value, palettes.settingsOf("remote").colorizeLogs !== false),
);

function tokenStyle(segment: LogPaintSegment): Record<string, string> | undefined {
  const color = ansiColor(palette.value, segment.fg);
  if (color === null && segment.bold !== true) {
    return undefined;
  }
  return {
    ...(color === null ? {} : { color }),
    ...(segment.bold === true ? { fontWeight: "700" } : {}),
  };
}
const matchLabel = computed(() => {
  if (findQuery.value.trim() === "") {
    return "";
  }
  if (matches.value.length === 0) {
    return "无匹配";
  }
  return `${currentIndex.value + 1}/${matches.value.length}`;
});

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

watch(matches, (next) => {
  if (next.length === 0) {
    currentIndex.value = 0;
    return;
  }
  if (currentIndex.value >= next.length) {
    currentIndex.value = 0;
  }
});

watch(findQuery, () => {
  currentIndex.value = 0;
  if (props.follow || findQuery.value.trim() === "") {
    return;
  }
  void nextTick(() => {
    viewport.value
      ?.querySelector<HTMLElement>("mark.is-current")
      ?.scrollIntoView({ block: "center", inline: "nearest" });
  });
});

onMounted(() => {
  window.addEventListener("keydown", onWindowKeydown, true);
});

onBeforeUnmount(() => {
  window.removeEventListener("keydown", onWindowKeydown, true);
  stopFollow();
});

function stopFollow(): void {
  if (timer !== null) {
    window.clearInterval(timer);
    timer = null;
  }
}

function isFindShortcut(event: KeyboardEvent): boolean {
  return (
    (event.ctrlKey || event.metaKey) &&
    !event.altKey &&
    !event.shiftKey &&
    event.key.toLowerCase() === "f"
  );
}

function onWindowKeydown(event: KeyboardEvent): void {
  if (isFindShortcut(event)) {
    event.preventDefault();
    event.stopPropagation();
    openFind();
    return;
  }
  if (!findOpen.value) {
    return;
  }
  if (event.key === "Escape") {
    event.preventDefault();
    event.stopPropagation();
    // First Escape clears the query; second closes the find bar.
    if (findQuery.value !== "") {
      findQuery.value = "";
      return;
    }
    closeFind();
    return;
  }
  if (event.key === "F3" || ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === "g")) {
    event.preventDefault();
    if (event.shiftKey) {
      prevMatch();
    } else {
      nextMatch();
    }
  }
}

function openFind(): void {
  findOpen.value = true;
  void nextTick(() => {
    findInput.value?.focus();
    findInput.value?.select();
  });
}

function toggleFind(): void {
  if (findOpen.value) {
    closeFind();
    return;
  }
  openFind();
}

function closeFind(): void {
  findOpen.value = false;
  findQuery.value = "";
  currentIndex.value = 0;
}

function nextMatch(): void {
  if (matches.value.length === 0) {
    return;
  }
  currentIndex.value = (currentIndex.value + 1) % matches.value.length;
  jumpToCurrent();
}

function prevMatch(): void {
  if (matches.value.length === 0) {
    return;
  }
  currentIndex.value = (currentIndex.value - 1 + matches.value.length) % matches.value.length;
  jumpToCurrent();
}

function jumpToCurrent(): void {
  // Jumping to a hit would be wasted if the next poll yanked the viewport back
  // to the tail, so following pauses for the duration of the inspection.
  emit("update:follow", false);
  void nextTick(() => {
    viewport.value
      ?.querySelector<HTMLElement>("mark.is-current")
      ?.scrollIntoView({ block: "center", inline: "nearest" });
  });
}

function onFindInputKeydown(event: KeyboardEvent): void {
  if (event.key !== "Enter") {
    return;
  }
  event.preventDefault();
  if (event.shiftKey) {
    prevMatch();
  } else {
    nextMatch();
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
        <button
          type="button"
          class="button button--small"
          :aria-pressed="findOpen"
          title="Ctrl+F"
          @click="toggleFind"
        >
          查找
        </button>
        <button type="button" class="button button--small" :disabled="loading" @click="emit('refresh')">
          刷新
        </button>
        <button type="button" class="button button--small" @click="emit('close')">返回</button>
      </span>
    </header>
    <div v-if="findOpen" class="find-bar" role="search">
      <label class="visually-hidden" for="host-log-find">在日志中查找</label>
      <input
        id="host-log-find"
        ref="findInput"
        v-model="findQuery"
        class="input find-input"
        type="search"
        placeholder="查找"
        autocomplete="off"
        @keydown="onFindInputKeydown"
      />
      <span class="find-count" aria-live="polite">{{ matchLabel }}</span>
      <button
        type="button"
        class="button button--small"
        :disabled="matches.length === 0"
        aria-label="上一个匹配"
        @click="prevMatch"
      >
        上一个
      </button>
      <button
        type="button"
        class="button button--small"
        :disabled="matches.length === 0"
        aria-label="下一个匹配"
        @click="nextMatch"
      >
        下一个
      </button>
      <button type="button" class="button button--small" aria-label="关闭查找" @click="closeFind">
        关闭
      </button>
    </div>
    <p v-if="error" class="error">{{ error }}</p>
    <pre v-if="!text" class="log-body mono">{{ loading ? "正在读取日志 …" : "暂无日志" }}</pre>
    <pre v-else ref="viewport" class="log-body mono"><template v-for="(segment, index) in segments" :key="index"><mark v-if="segment.matchIndex !== null" :class="{ 'is-current': segment.matchIndex === currentIndex }" :style="tokenStyle(segment)">{{ segment.text }}</mark><span v-else-if="segment.fg !== null || segment.bold" :style="tokenStyle(segment)">{{ segment.text }}</span><template v-else>{{ segment.text }}</template></template></pre>
  </section>
</template>

<style scoped>
.log-pane {
  display: flex;
  flex-direction: column;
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

.find-bar {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--space-1);
  margin-bottom: var(--space-2);
}

.find-input {
  width: 160px;
  min-height: 26px;
  padding: 3px var(--space-2);
  font-size: 12px;
}

.find-count {
  min-width: 4.5em;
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

.log-body mark {
  padding: 0 1px;
  color: inherit;
  background: var(--state-warn-soft);
  border-radius: 2px;
  box-shadow: inset 0 0 0 1px var(--state-warn);
}

.log-body mark.is-current {
  color: var(--accent-text);
  background: var(--accent);
  box-shadow: none;
}

.error {
  color: var(--state-error);
  font-size: 12px;
}
</style>
