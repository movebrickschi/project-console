<script setup lang="ts">
import { writeClipboard } from "../utils/clipboard";
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from "vue";

import type { LogStream, RunId } from "../api/generated";
import { useLogsStore, type LogRow } from "../stores/logs";
import { useUiStore } from "../stores/ui";
import { parseAnsi, stripAnsi, type AnsiSegment } from "../utils/ansi";
import ErrorNotice from "./ErrorNotice.vue";
import LoadingState from "./LoadingState.vue";
import SelectMenu from "./SelectMenu.vue";

const ROW_HEIGHT = 18;
/** Rows held ready beyond each edge of the viewport.
 *
 * Sized for a wheel flick rather than a drag. The compositor scrolls the rows
 * that are already painted while the main thread is still building the next
 * window, so whatever lies past this margin shows as empty background until it
 * catches up — the flicker of a fast scroll. Twelve rows was a fifth of a
 * second at flick speed; this is a little over half a screen either way. */
const OVERSCAN = 32;
const NEAR_BOTTOM_PX = 24;
/** Ceiling on how far one frame of a drag past the edge may scroll. */
const AUTO_SCROLL_STEP_PX = 40;

const props = defineProps<{ runId: RunId | null; title?: string }>();

const logs = useLogsStore();
const ui = useUiStore();

const viewport = ref<HTMLElement | null>(null);
const scrollTop = ref(0);
const viewportHeight = ref(320);
const follow = ref(true);
const streamFilter = ref<"all" | LogStream>("all");
const search = ref("");

let resizeObserver: ResizeObserver | null = null;

const needle = computed(() => search.value.trim().toLocaleLowerCase());

const visibleRows = computed(() => {
  const stream = streamFilter.value;
  const query = needle.value;
  if (stream === "all" && query === "") {
    return logs.rows;
  }
  return logs.rows.filter((row) => {
    if (stream !== "all" && row.stream !== stream) {
      return false;
    }
    return query === "" || row.plain.includes(query);
  });
});

const totalHeight = computed(() => visibleRows.value.length * ROW_HEIGHT);

/** Widest line of the filtered set, in monospace columns.
 *
 * Taken over the whole set rather than the rendered window. Letting
 * `max-content` decide the extent on its own meant it tracked whatever happened
 * to be on screen: scrolling past a block of long lines shrank the scrollable
 * width back, which clamped any sideways scroll position and made the
 * horizontal scrollbar come and go.
 *
 * `plain` is escape-free, so its length is the column count for the ASCII build
 * tools emit and an undercount for full-width characters. That is why it is a
 * floor under `max-content` and not the width itself. */
const widestColumns = computed(() =>
  visibleRows.value.reduce((widest, row) => Math.max(widest, row.plain.length), 0),
);

/** Width of the sequence column, sized to the digits actually in use.
 *
 * A fixed column has to be wide enough for the longest run anyone might open,
 * so a short one spent most of it on empty space and read as though the log
 * were indented for no reason. Sequence numbers only ascend, so this widens a
 * character at a time and never narrows mid-run. */
const seqWidth = computed(() => {
  const largest = visibleRows.value.at(-1)?.seq ?? 0;
  return `${Math.max(2, String(largest).length)}ch`;
});

/* Selected rows are held as a pair of sequence numbers, not as DOM nodes.
 *
 * At most a hundred of up to twenty thousand rows exist at any moment, so a
 * native selection cannot reach beyond what is on screen: dragging to the edge
 * unmounts the row the selection started at and the browser discards it.
 * Sequence numbers outlive the row leaving the DOM, and stay meaningful when
 * the filter narrows underneath them.
 *
 * Native selection is left alone everywhere else — it is still the only way to
 * take half a line or double-click a path. The two never contend for a drag
 * because this one is worked from the gutter, which carries no selectable text. */
const selectionAnchor = ref<number | null>(null);
const selectionFocus = ref<number | null>(null);

const selectedRange = computed(() => {
  const anchor = selectionAnchor.value;
  const focus = selectionFocus.value;
  if (anchor === null || focus === null) {
    return null;
  }
  return { low: Math.min(anchor, focus), high: Math.max(anchor, focus) };
});

const selectedRows = computed(() => {
  const range = selectedRange.value;
  if (range === null) {
    return [];
  }
  return visibleRows.value.filter((row) => row.seq >= range.low && row.seq <= range.high);
});

function isSelected(row: LogRow): boolean {
  const range = selectedRange.value;
  return range !== null && row.seq >= range.low && row.seq <= range.high;
}

function clearRowSelection(): void {
  selectionAnchor.value = null;
  selectionFocus.value = null;
}

function selectAllRows(): void {
  const first = visibleRows.value[0];
  const last = visibleRows.value.at(-1);
  if (first === undefined || last === undefined) {
    return;
  }
  window.getSelection()?.removeAllRanges();
  selectionAnchor.value = first.seq;
  selectionFocus.value = last.seq;
}

/* The window is kept as two numbers rather than one `{ first, last }` object.
   A computed only wakes its dependents when the value actually changed, and a
   freshly built object never compares equal, so the object form re-rendered
   every row on every scroll event. Wheel scrolling fires one per frame while
   the window itself only moves once per row scrolled, so the object form was
   spending roughly eighteen renders on each one that changed anything. */
const windowFirst = computed(() =>
  Math.max(0, Math.floor(scrollTop.value / ROW_HEIGHT) - OVERSCAN),
);

const windowLast = computed(() => {
  const count = Math.ceil(viewportHeight.value / ROW_HEIGHT) + OVERSCAN * 2;
  return Math.min(visibleRows.value.length, windowFirst.value + count);
});

/** Only the rows inside the viewport window are rendered. */
const renderedRows = computed(() => visibleRows.value.slice(windowFirst.value, windowLast.value));

const offsetTop = computed(() => windowFirst.value * ROW_HEIGHT);

const rowsStyle = computed(() => ({
  transform: `translateY(${offsetTop.value}px)`,
  minWidth: `max(100%, calc(var(--log-gutter) + ${widestColumns.value}ch))`,
}));

const streamCounts = computed(() => {
  let stdout = 0;
  let stderr = 0;
  let system = 0;
  for (const row of logs.rows) {
    if (row.stream === "stdout") {
      stdout += 1;
    } else if (row.stream === "stderr") {
      stderr += 1;
    } else {
      system += 1;
    }
  }
  return { stdout, stderr, system };
});

const gapNotice = computed(() => {
  if (logs.gaps.length === 0) {
    return null;
  }
  const total = logs.gaps.reduce(
    (sum, gap) => sum + (gap.lastMissingSeq - gap.firstMissingSeq + 1),
    0,
  );
  return `${logs.gaps.length} 处日志缺口，共约 ${total} 行不可用（已被保留策略清理或推送丢弃）。`;
});

/* Both of these are called from the template, so they run for every rendered
   row on every render. Parsing escape sequences and building style objects
   there put that work on the scroll path, where there is no budget for it, and
   handed Vue new objects each time so nothing could be diffed away. The rows
   are immutable once received, so the results are cached against them; a
   WeakMap releases the entry when the buffer trims the row. */
const segmentCache = new WeakMap<LogRow, AnsiSegment[]>();
const styleCache = new WeakMap<AnsiSegment, Record<string, string>>();

function segmentsOf(row: LogRow): AnsiSegment[] {
  let segments = segmentCache.get(row);
  if (segments === undefined) {
    segments = parseAnsi(row.text);
    segmentCache.set(row, segments);
  }
  return segments;
}

function buildStyle(segment: AnsiSegment): Record<string, string> {
  const style: Record<string, string> = {};
  if (segment.color !== null) {
    style["color"] = segment.color;
  }
  if (segment.background !== null) {
    // longhand — `background` shorthand would wipe background-image if present
    style["backgroundColor"] = segment.background;
  }
  if (segment.bold) {
    style["fontWeight"] = "700";
  }
  if (segment.dim) {
    style["opacity"] = "0.7";
  }
  if (segment.italic) {
    style["fontStyle"] = "italic";
  }
  if (segment.underline) {
    style["textDecoration"] = "underline";
  }
  return style;
}

function segmentStyle(segment: AnsiSegment): Record<string, string> {
  let style = styleCache.get(segment);
  if (style === undefined) {
    style = buildStyle(segment);
    styleCache.set(segment, style);
  }
  return style;
}

/** Sizes the row window from the border box, deliberately not `clientHeight`.
 *
 * A horizontal scrollbar eats into the client height, and that fed a loop: one
 * row fewer in the window changes the longest line rendered, which changes the
 * scrollable width, which takes the scrollbar away again. Scrolling into a
 * block of long lines used to set it oscillating. The border box does not move
 * when a scrollbar appears, so the window no longer depends on it — the few
 * pixels this overstates the viewport by cost at most one extra rendered row. */
function measure(): void {
  const element = viewport.value;
  if (element !== null) {
    viewportHeight.value = element.getBoundingClientRect().height;
  }
}

let dragFrame = 0;
let pointerY = 0;

/** The row at a viewport-relative y, rendered or not.
 *
 * Worked out from the scroll offset rather than by hit-testing, so a drag can
 * name rows that were never in the DOM. */
function rowAt(clientY: number): LogRow | undefined {
  const element = viewport.value;
  const rows = visibleRows.value;
  if (element === null || rows.length === 0) {
    return undefined;
  }
  const offset = clientY - element.getBoundingClientRect().top + element.scrollTop;
  const index = Math.min(rows.length - 1, Math.max(0, Math.floor(offset / ROW_HEIGHT)));
  return rows[index];
}

function extendSelectionTo(clientY: number): void {
  const row = rowAt(clientY);
  if (row !== undefined) {
    selectionFocus.value = row.seq;
  }
}

/** Carries a drag on past the edge of the viewport, a frame at a time. */
function onDragFrame(): void {
  const element = viewport.value;
  if (element !== null) {
    const box = element.getBoundingClientRect();
    const above = box.top - pointerY;
    const below = pointerY - box.bottom;
    const overshoot = above > 0 ? -above : below > 0 ? below : 0;
    if (overshoot !== 0) {
      // Capped, or a pointer parked well outside would cross the whole buffer
      // in a handful of frames.
      const step = Math.sign(overshoot) * Math.min(Math.abs(overshoot), AUTO_SCROLL_STEP_PX);
      element.scrollTop += step;
      scrollTop.value = element.scrollTop;
      extendSelectionTo(pointerY);
    }
  }
  dragFrame = requestAnimationFrame(onDragFrame);
}

function endDrag(): void {
  window.removeEventListener("pointermove", onDragMove);
  // `pointerup` can go missing when the pointer is released outside the window,
  // and the frame loop would then run for the life of the view.
  window.removeEventListener("pointercancel", endDrag);
  if (dragFrame !== 0) {
    cancelAnimationFrame(dragFrame);
    dragFrame = 0;
  }
}

function onDragMove(event: PointerEvent): void {
  pointerY = event.clientY;
  extendSelectionTo(event.clientY);
}

/** The gutter is the handle for row selection; it holds no selectable text. */
function onGutterPointerDown(row: LogRow, event: PointerEvent): void {
  if (event.button !== 0) {
    return;
  }
  event.preventDefault();
  window.getSelection()?.removeAllRanges();
  if (event.shiftKey && selectionAnchor.value !== null) {
    selectionFocus.value = row.seq;
  } else {
    selectionAnchor.value = row.seq;
    selectionFocus.value = row.seq;
  }
  pointerY = event.clientY;
  endDrag();
  window.addEventListener("pointermove", onDragMove);
  window.addEventListener("pointerup", endDrag, { once: true });
  window.addEventListener("pointercancel", endDrag, { once: true });
  dragFrame = requestAnimationFrame(onDragFrame);
}

/** A drag in the text starts a native selection, and two live selections would
 *  leave copy with no way to tell which one was meant. */
function onViewportPointerDown(event: PointerEvent): void {
  const target = event.target;
  if (target instanceof Element && target.closest(".seq") !== null) {
    return;
  }
  clearRowSelection();
}

/** Copies the selected rows, or the whole filtered log when none are selected. */
async function copyRows(): Promise<void> {
  const rows = selectedRows.value.length > 0 ? selectedRows.value : visibleRows.value;
  if (rows.length === 0) {
    return;
  }
  // Stripped again here rather than reusing `plain`, which is lowercased for
  // searching and would hand back something the process never printed.
  const text = rows.map((row) => stripAnsi(row.text)).join("\n");
  if (await writeClipboard(text)) {
    ui.notify("success", `已复制 ${rows.length} 行`);
  } else {
    ui.notify("error", "无法访问剪贴板，请手动选择文本复制");
  }
}

function onKeydown(event: KeyboardEvent): void {
  const modifier = event.ctrlKey || event.metaKey;
  const key = event.key.toLowerCase();
  if (modifier && key === "a") {
    // Left to the browser this would reach only the rendered window.
    event.preventDefault();
    selectAllRows();
    return;
  }
  if (modifier && key === "c" && selectedRows.value.length > 0) {
    event.preventDefault();
    void copyRows();
    return;
  }
  if (event.key === "Escape") {
    clearRowSelection();
  }
}

function onClearView(): void {
  clearRowSelection();
  logs.clearView();
}

function onScroll(): void {
  const element = viewport.value;
  if (element === null) {
    return;
  }
  scrollTop.value = element.scrollTop;
  const distance = element.scrollHeight - element.scrollTop - element.clientHeight;
  // Scrolling away pauses tail following; returning to the bottom resumes it.
  follow.value = distance <= NEAR_BOTTOM_PX;
}

async function scrollToBottom(): Promise<void> {
  await nextTick();
  const element = viewport.value;
  if (element === null) {
    return;
  }
  element.scrollTop = element.scrollHeight;
  scrollTop.value = element.scrollTop;
}

function toggleFollow(): void {
  follow.value = !follow.value;
  if (follow.value) {
    void scrollToBottom();
  }
}

watch(
  () => props.runId,
  (next) => {
    follow.value = true;
    clearRowSelection();
    void logs.openRun(next).then(scrollToBottom);
  },
  { immediate: true },
);

watch(
  () => logs.rowCount,
  () => {
    if (follow.value) {
      void scrollToBottom();
    }
  },
);

watch([streamFilter, needle], () => {
  if (follow.value) {
    void scrollToBottom();
  }
});

onMounted(() => {
  measure();
  if (typeof ResizeObserver === "function" && viewport.value !== null) {
    resizeObserver = new ResizeObserver(measure);
    resizeObserver.observe(viewport.value);
  } else {
    window.addEventListener("resize", measure);
  }
});

onBeforeUnmount(() => {
  resizeObserver?.disconnect();
  window.removeEventListener("resize", measure);
  endDrag();
  void logs.openRun(null);
});
</script>

<template>
  <section class="viewer card" :style="{ '--log-seq-width': seqWidth }">
    <div class="panel-title toolbar">
      <div class="row title-group">
        <h2 class="title truncate">{{ title ?? "日志" }}</h2>
        <!-- For actions that belong to whatever the title names rather than to
             the log itself, so they read against it instead of against the
             filters on the right. -->
        <slot name="title-actions"></slot>
      </div>

      <div class="row toolbar-controls">
        <label class="visually-hidden" for="log-stream">流过滤</label>
        <SelectMenu
          id="log-stream"
          v-model="streamFilter"
          class="stream"
          :options="[
            { value: 'all', label: `全部 (${logs.rowCount})` },
            { value: 'stdout', label: `stdout (${streamCounts.stdout})` },
            { value: 'stderr', label: `stderr (${streamCounts.stderr})` },
            { value: 'system', label: `system (${streamCounts.system})` },
          ]"
        />

        <label class="visually-hidden" for="log-search">搜索日志</label>
        <input
          id="log-search"
          v-model="search"
          class="input search"
          type="search"
          placeholder="过滤文本"
        />

        <button
          type="button"
          class="button button--small follow-toggle"
          :aria-pressed="follow"
          @click="toggleFollow"
        >
          {{ follow ? "跟随尾部" : "已暂停" }}
        </button>
        <button
          type="button"
          class="button button--small"
          title="复制选中的行；没有选中时复制当前过滤下的全部行"
          @click="copyRows"
        >
          复制
        </button>
        <button type="button" class="button button--small" @click="onClearView">清屏</button>
      </div>
    </div>

    <p v-if="gapNotice" class="notice" role="status">{{ gapNotice }}</p>
    <p v-if="logs.truncated" class="notice muted">
      视图仅保留最近的日志行，完整历史仍可通过守护进程按序号读取。
    </p>

    <ErrorNotice
      v-if="logs.error"
      :error="logs.error"
      retry-label="重新加载"
      @retry="logs.backfill(0)"
    />

    <div
      ref="viewport"
      class="viewport"
      tabindex="0"
      role="log"
      aria-live="off"
      :aria-label="`${title ?? '日志'}输出`"
      @scroll="onScroll"
      @keydown="onKeydown"
      @pointerdown="onViewportPointerDown"
    >
      <LoadingState v-if="logs.loading && logs.rowCount === 0" label="读取日志" />
      <p v-else-if="runId === null" class="placeholder muted">选择一个运行实例以查看日志。</p>
      <p v-else-if="visibleRows.length === 0" class="placeholder muted">
        {{ logs.rowCount === 0 ? "该运行还没有日志输出。" : "没有匹配当前过滤条件的日志行。" }}
      </p>
      <div v-else class="spacer" :style="{ height: `${totalHeight}px` }">
        <div class="rows" :style="rowsStyle">
          <div
            v-for="row in renderedRows"
            :key="row.seq"
            class="line"
            :class="[`line--${row.stream}`, { 'line--selected': isSelected(row) }]"
          >
            <span class="seq" @pointerdown="onGutterPointerDown(row, $event)">{{ row.seq }}</span>
            <span class="text">
              <span
                v-for="(segment, index) in segmentsOf(row)"
                :key="index"
                :style="segmentStyle(segment)"
                >{{ segment.text }}</span
              >
            </span>
          </div>
        </div>
      </div>
    </div>

    <footer class="status muted">
      <span>{{ visibleRows.length }} / {{ logs.rowCount }} 行</span>
      <span v-if="logs.lastSeq > 0">最新序号 {{ logs.lastSeq }}</span>
      <span v-if="logs.droppedBatches > 0">已丢弃推送 {{ logs.droppedBatches }}</span>
      <span v-if="selectedRows.length > 0" role="status">已选 {{ selectedRows.length }} 行</span>
      <span class="spacer"></span>
      <span>{{ follow ? "自动滚动" : "已暂停滚动" }}</span>
    </footer>
  </section>
</template>

<style scoped>
.viewer {
  /* Overridden per run from `seqWidth`; this is only the width before any log
     has arrived. */
  --log-seq-width: 2ch;
  /* One gap between the sequence number and the text, plus the line's own
     padding on both sides. Added to the widest line to size the row area. */
  --log-gutter: calc(var(--log-seq-width) + var(--space-3) * 3);

  display: flex;
  flex-direction: column;
  min-height: 0;
  overflow: hidden;
}

/* The notices above the log surface come and go, so the surface cannot be
   addressed by row position: a fixed row template gives the free space to
   whichever child lands on the flexible row, which with no notice showing was
   the footer. */
.viewer > *:not(.viewport) {
  flex: none;
}

.toolbar {
  flex-wrap: wrap;
}

/* `min-width: 0` so the title still truncates rather than pushing whatever the
   slot holds out of the toolbar. */
.title-group {
  min-width: 0;
}

.title {
  font-size: 14px;
}

.toolbar-controls {
  flex-wrap: wrap;
}

/* The controls form a right-aligned group, so whatever changes width in it
   drags everything to its left along with it. These two are the ones that
   change with the log rather than with the window: the counts gain a digit as
   output arrives, and the toggle's label is a character shorter while paused.
   Scrolling near the tail flips that label repeatedly, which showed up as the
   whole toolbar shuddering sideways. Both reserve their widest state instead. */
.stream {
  width: 160px;
}

.follow-toggle {
  /* Holds 跟随尾部; 已暂停 is one character narrower. */
  min-width: calc(4em + var(--space-2) * 2 + 2px);
}

.search {
  width: 180px;
}

.notice {
  padding: var(--space-2) var(--space-4);
  border-bottom: 1px solid var(--line-soft);
  background: var(--state-warn-soft);
  color: var(--state-warn);
  font-size: 12px;
}

.notice.muted {
  background: var(--surface-sunken);
  color: var(--text-muted);
}

.viewport {
  position: relative;
  flex: 1;
  min-height: 240px;
  overflow: auto;
  background: var(--surface-code);
  contain: strict;
}

.spacer {
  position: relative;
}

.rows {
  position: absolute;
  top: 0;
  left: 0;
  /* Widen to the longest rendered line so the viewport scrolls sideways to it.
     The floor comes from `widestColumns`, which measures the whole filtered set
     rather than the window, so the extent holds still while scrolling.
     `max-content` stays as the backstop for lines that floor undercounts. */
  width: max-content;
  /* The type is set here rather than on the line because both the sequence
     column and the width floor above are measured in `ch`, and `ch` is read
     from the font of whichever element the length lands on. Declared on the
     lines instead, those two would have been counting characters of the
     surrounding sans face. */
  font-family: var(--font-mono);
  font-size: 12px;
  will-change: transform;
}

.line {
  display: flex;
  gap: var(--space-3);
  min-width: 100%;
  height: 18px;
  padding: 0 var(--space-3);
  line-height: 18px;
  white-space: pre;
}

/* Wins over the system banding below: a row can be both, and which one the
   reader is looking for is the one they just selected. */
.line--selected,
.line--selected.line--system {
  background: var(--accent-soft);
}

.line--stderr .text {
  color: var(--stream-stderr);
}

/* The daemon's own annotations, of which the line reporting how the run ended
   is the one worth finding. Banded instead of dimmed: it is the only line that
   states an outcome, and the process output around it is often all stderr. */
.line--system {
  background: var(--surface-sunken);
}

.line--system .text {
  color: var(--stream-system);
  font-style: italic;
}

.seq {
  flex: none;
  width: var(--log-seq-width);
  color: var(--text-muted);
  text-align: right;
  font-variant-numeric: tabular-nums;
  /* Also what keeps the gutter free to act as the row-selection handle. */
  user-select: none;
  cursor: default;
}

.text {
  flex: none;
  color: var(--stream-stdout);
}

.placeholder {
  padding: var(--space-5);
  font-size: 13px;
  text-align: center;
}

.status {
  display: flex;
  align-items: center;
  gap: var(--space-3);
  padding: var(--space-2) var(--space-4);
  border-top: 1px solid var(--line-soft);
  font-size: 12px;
  font-variant-numeric: tabular-nums;
}
</style>
