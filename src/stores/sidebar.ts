import { defineStore } from "pinia";
import { computed, ref } from "vue";

/** Narrower than this and the nav labels start wrapping. */
export const SIDEBAR_MIN_WIDTH = 176;
/** Wider than this and the drawer is eating the view it exists to reach. */
export const SIDEBAR_MAX_WIDTH = 420;
export const SIDEBAR_DEFAULT_WIDTH = 232;
/** A 36px target plus the padding that centres it. */
export const SIDEBAR_RAIL_WIDTH = 60;
/**
 * How long the pointer has to stay before the drawer opens. Long enough that
 * crossing the rail on the way somewhere else leaves the view alone, short
 * enough that aiming at the menu still feels answered.
 */
export const SIDEBAR_HOVER_DELAY = 100;

const WIDTH_KEY = "console.sidebar.width";

function clampWidth(px: number): number {
  return Math.min(SIDEBAR_MAX_WIDTH, Math.max(SIDEBAR_MIN_WIDTH, Math.round(px)));
}

/** Reading a remembered layout is best-effort; a locked-down store is not fatal. */
function readStored(key: string): string | null {
  try {
    return window.localStorage.getItem(key);
  } catch {
    return null;
  }
}

function writeStored(key: string, value: string): void {
  try {
    window.localStorage.setItem(key, value);
  } catch {
    // Losing the remembered layout is never worth failing an interaction over.
  }
}

function storedWidth(): number {
  const raw = readStored(WIDTH_KEY);
  const parsed = raw === null ? Number.NaN : Number.parseInt(raw, 10);
  return Number.isNaN(parsed) ? SIDEBAR_DEFAULT_WIDTH : clampWidth(parsed);
}

/**
 * The shell drawer: an icon rail that opens to the full menu while it is being
 * used, at a width the user chose, and pushes the workspace instead of covering
 * it. Nothing latches it open, so the rail is the resting state and there is
 * no setting to restore beyond that width.
 */
export const useSidebarStore = defineStore("sidebar", () => {
  const hovered = ref(false);
  /** Keyboard focus, which has no pointer to hold the drawer open with. */
  const focused = ref(false);
  const resizing = ref(false);
  /** The width the drawer opens to; the rail is a state, not a lost setting. */
  const expandedWidth = ref(storedWidth());

  let openTimer: ReturnType<typeof setTimeout> | undefined;

  /** A drag that has pulled the pointer past the edge is still using the drawer. */
  const collapsed = computed(() => !hovered.value && !focused.value && !resizing.value);
  const width = computed(() => (collapsed.value ? SIDEBAR_RAIL_WIDTH : expandedWidth.value));

  function cancelPendingOpen(): void {
    if (openTimer !== undefined) {
      clearTimeout(openTimer);
      openTimer = undefined;
    }
  }

  /** Opens only once the pointer has stayed, so a pointer passing by is ignored. */
  function pointerEnter(): void {
    cancelPendingOpen();
    openTimer = setTimeout(() => {
      openTimer = undefined;
      hovered.value = true;
    }, SIDEBAR_HOVER_DELAY);
  }

  /** Leaving closes at once so the workspace gets the column back. */
  function pointerLeave(): void {
    cancelPendingOpen();
    hovered.value = false;
  }

  function focusEnter(): void {
    focused.value = true;
  }

  function focusLeave(): void {
    focused.value = false;
  }

  /** A drag writes once when it ends rather than on every pointer move. */
  function resizeTo(px: number): void {
    expandedWidth.value = clampWidth(px);
    if (!resizing.value) {
      writeStored(WIDTH_KEY, String(expandedWidth.value));
    }
  }

  /** Nudges the edge, as the keyboard does. */
  function resizeBy(delta: number): void {
    resizeTo(expandedWidth.value + delta);
  }

  function reset(): void {
    resizeTo(SIDEBAR_DEFAULT_WIDTH);
  }

  function beginResize(): void {
    resizing.value = true;
  }

  function endResize(): void {
    resizing.value = false;
    writeStored(WIDTH_KEY, String(expandedWidth.value));
  }

  return {
    collapsed,
    expandedWidth,
    width,
    resizing,
    pointerEnter,
    pointerLeave,
    focusEnter,
    focusLeave,
    resizeTo,
    resizeBy,
    reset,
    beginResize,
    endResize,
  };
});
