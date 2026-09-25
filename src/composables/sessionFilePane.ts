import { computed, ref } from "vue";

/** Narrower than this and the tree crumbs start colliding with the tools. */
export const FILE_PANE_MIN_WIDTH = 180;
/** Wider than this and the terminal is squeezed into a sliver. */
export const FILE_PANE_MAX_WIDTH = 560;
export const FILE_PANE_DEFAULT_WIDTH = 248;
export const FILE_PANE_COLLAPSED_WIDTH = 32;
/** Keep at least this much horizontal room for the SSH terminal. */
export const TERMINAL_MIN_WIDTH = 280;
/** Host monitor panel width when expanded (see HostMonitorPanel styles). */
export const MONITOR_EXPANDED_WIDTH = 332;
/** Host monitor panel width when collapsed. */
export const MONITOR_COLLAPSED_WIDTH = 32;

const WIDTH_KEY = "pc.files.width";

/** Dynamic ceiling so the terminal never shrinks below TERMINAL_MIN_WIDTH. */
const widthBudgetMax = ref<number | null>(null);

function effectiveMaxWidth(): number {
  if (widthBudgetMax.value === null) {
    return FILE_PANE_MAX_WIDTH;
  }
  return Math.min(FILE_PANE_MAX_WIDTH, Math.max(0, Math.floor(widthBudgetMax.value)));
}

function clampWidth(px: number): number {
  const max = effectiveMaxWidth();
  if (max < FILE_PANE_MIN_WIDTH) {
    // Budget too tight for a usable tree: callers should collapse rather than
    // crush the terminal. Keep the remembered width untouched here.
    return Math.min(FILE_PANE_MIN_WIDTH, Math.max(0, Math.round(px)));
  }
  return Math.min(max, Math.max(FILE_PANE_MIN_WIDTH, Math.round(px)));
}

function readStored(): number {
  try {
    const raw = window.localStorage.getItem(WIDTH_KEY);
    const parsed = raw === null ? Number.NaN : Number.parseInt(raw, 10);
    return Number.isNaN(parsed) ? FILE_PANE_DEFAULT_WIDTH : clampWidth(parsed);
  } catch {
    return FILE_PANE_DEFAULT_WIDTH;
  }
}

function writeStored(px: number): void {
  try {
    window.localStorage.setItem(WIDTH_KEY, String(px));
  } catch {
    // Remembering the width is convenience, not a requirement.
  }
}

const expandedWidth = ref(FILE_PANE_DEFAULT_WIDTH);
const resizing = ref(false);
let hydrated = false;

/**
 * Shared width of the SSH session file tree. Every session pane reads the same
 * column so dragging one edge does not leave the next tab at the old size.
 */
export function useSessionFilePaneLayout() {
  if (!hydrated) {
    expandedWidth.value = readStored();
    hydrated = true;
  }

  const width = computed(() => expandedWidth.value);

  function resizeTo(px: number): void {
    expandedWidth.value = clampWidth(px);
    if (!resizing.value) {
      writeStored(expandedWidth.value);
    }
  }

  function resizeBy(delta: number): void {
    resizeTo(expandedWidth.value + delta);
  }

  function reset(): void {
    resizeTo(FILE_PANE_DEFAULT_WIDTH);
  }

  function beginResize(): void {
    resizing.value = true;
  }

  function endResize(): void {
    resizing.value = false;
    writeStored(expandedWidth.value);
  }

  const maxWidth = computed(() => Math.max(FILE_PANE_MIN_WIDTH, effectiveMaxWidth()));

  /**
   * Caps the file pane from the available main-area width, reserving the
   * monitor column and a minimum terminal width. Returns whether the pane
   * should collapse because the budget is below FILE_PANE_MIN_WIDTH.
   */
  function applyWidthBudget(availableMainPx: number, monitorExpanded: boolean): boolean {
    const monitor = monitorExpanded ? MONITOR_EXPANDED_WIDTH : MONITOR_COLLAPSED_WIDTH;
    const budget = availableMainPx - monitor - TERMINAL_MIN_WIDTH;
    widthBudgetMax.value = budget;
    if (budget >= FILE_PANE_MIN_WIDTH) {
      const next = clampWidth(expandedWidth.value);
      if (next !== expandedWidth.value) {
        expandedWidth.value = next;
        if (!resizing.value) {
          writeStored(expandedWidth.value);
        }
      }
    }
    return budget < FILE_PANE_MIN_WIDTH;
  }

  function clearWidthBudget(): void {
    widthBudgetMax.value = null;
  }

  return {
    expandedWidth,
    resizing,
    width,
    maxWidth,
    resizeTo,
    resizeBy,
    reset,
    beginResize,
    endResize,
    applyWidthBudget,
    clearWidthBudget,
  };
}

/** Vitest: drop module state so a remembered width cannot leak between cases. */
export function resetSessionFilePaneLayout(): void {
  hydrated = false;
  resizing.value = false;
  expandedWidth.value = FILE_PANE_DEFAULT_WIDTH;
  widthBudgetMax.value = null;
}
