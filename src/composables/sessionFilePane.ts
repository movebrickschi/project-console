import { computed, ref } from "vue";

/** Narrower than this and the tree crumbs start colliding with the tools. */
export const FILE_PANE_MIN_WIDTH = 180;
/** Wider than this and the terminal is squeezed into a sliver. */
export const FILE_PANE_MAX_WIDTH = 560;
export const FILE_PANE_DEFAULT_WIDTH = 248;
export const FILE_PANE_COLLAPSED_WIDTH = 32;

const WIDTH_KEY = "pc.files.width";

function clampWidth(px: number): number {
  return Math.min(FILE_PANE_MAX_WIDTH, Math.max(FILE_PANE_MIN_WIDTH, Math.round(px)));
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

  return {
    expandedWidth,
    resizing,
    width,
    resizeTo,
    resizeBy,
    reset,
    beginResize,
    endResize,
  };
}

/** Vitest: drop module state so a remembered width cannot leak between cases. */
export function resetSessionFilePaneLayout(): void {
  hydrated = false;
  resizing.value = false;
  expandedWidth.value = FILE_PANE_DEFAULT_WIDTH;
}
