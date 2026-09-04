import { computed, ref } from "vue";

/** Inset from the viewport so a drag cannot park the panel under the screen edge. */
export const INSPECT_FRAME_MARGIN = 12;
/** Narrower than this and the process table's action cells start colliding. */
export const INSPECT_FRAME_MIN_WIDTH = 640;
/** Shorter than this and the table header plus one row no longer fit. */
export const INSPECT_FRAME_MIN_HEIGHT = 400;
export const INSPECT_FRAME_DEFAULT_WIDTH = 1180;
export const INSPECT_FRAME_DEFAULT_HEIGHT = 720;
export const INSPECT_FRAME_KEY = "pc.inspect.frame";
export const INSPECT_PROC_WIDTHS_KEY = "pc.inspect.proc.widths";
export const INSPECT_CONN_WIDTHS_KEY = "pc.inspect.conn.widths";
export const INSPECT_COL_MAX_WIDTH = 720;
export const INSPECT_RESIZE_STEP = 16;

export const INSPECT_RESIZE_EDGES = ["n", "s", "e", "w", "ne", "nw", "se", "sw"] as const;
export type InspectResizeEdge = (typeof INSPECT_RESIZE_EDGES)[number];

export type ProcWidthId =
  | "check"
  | "kind"
  | "name"
  | "pid"
  | "user"
  | "state"
  | "cpu"
  | "mem"
  | "start"
  | "command"
  | "actions";

export type ConnWidthId = "protocol" | "local" | "remote" | "state" | "pid" | "process";

/** Pixel widths that fill the default 1180px panel without a horizontal scroll. */
export const PROC_WIDTH_DEFAULTS: Record<ProcWidthId, number> = {
  check: 36,
  kind: 72,
  name: 240,
  pid: 60,
  user: 68,
  state: 52,
  cpu: 58,
  mem: 64,
  start: 104,
  command: 180,
  actions: 222,
};

export const PROC_WIDTH_MIN: Record<ProcWidthId, number> = {
  check: 32,
  kind: 48,
  name: 80,
  pid: 48,
  user: 48,
  state: 44,
  cpu: 48,
  mem: 48,
  start: 72,
  command: 80,
  actions: 140,
};

export const CONN_WIDTH_DEFAULTS: Record<ConnWidthId, number> = {
  protocol: 64,
  local: 200,
  remote: 200,
  state: 80,
  pid: 64,
  process: 160,
};

export const CONN_WIDTH_MIN: Record<ConnWidthId, number> = {
  protocol: 48,
  local: 80,
  remote: 80,
  state: 48,
  pid: 48,
  process: 80,
};

export const CONN_COLUMNS: { id: ConnWidthId; label: string }[] = [
  { id: "protocol", label: "协议" },
  { id: "local", label: "本机地址" },
  { id: "remote", label: "对方地址" },
  { id: "state", label: "状态" },
  { id: "pid", label: "PID" },
  { id: "process", label: "进程" },
];

function clamp(n: number, min: number, max: number): number {
  return Math.min(max, Math.max(min, Math.round(n)));
}

function readJson(key: string): unknown {
  try {
    const raw = window.localStorage.getItem(key);
    return raw === null ? null : JSON.parse(raw);
  } catch {
    return null;
  }
}

function writeJson(key: string, value: unknown): void {
  try {
    window.localStorage.setItem(key, JSON.stringify(value));
  } catch {
    // Remembering layout is convenience, not a requirement.
  }
}

function readFrame(): { width: number; height: number } {
  const parsed = readJson(INSPECT_FRAME_KEY);
  if (parsed === null || typeof parsed !== "object" || Array.isArray(parsed)) {
    return { width: INSPECT_FRAME_DEFAULT_WIDTH, height: INSPECT_FRAME_DEFAULT_HEIGHT };
  }
  const rec = parsed as Record<string, unknown>;
  return {
    width: typeof rec.width === "number" && Number.isFinite(rec.width) ? rec.width : INSPECT_FRAME_DEFAULT_WIDTH,
    height: typeof rec.height === "number" && Number.isFinite(rec.height) ? rec.height : INSPECT_FRAME_DEFAULT_HEIGHT,
  };
}

function readWidths<K extends string>(
  key: string,
  defaults: Record<K, number>,
  mins: Record<K, number>,
): Record<K, number> {
  const parsed = readJson(key);
  const next = { ...defaults };
  if (parsed === null || typeof parsed !== "object" || Array.isArray(parsed)) {
    return next;
  }
  const rec = parsed as Record<string, unknown>;
  for (const id of Object.keys(defaults) as K[]) {
    const value = rec[id];
    if (typeof value === "number" && Number.isFinite(value)) {
      next[id] = clamp(value, mins[id], INSPECT_COL_MAX_WIDTH);
    }
  }
  return next;
}

/**
 * Position and size of the process inspect panel. Size is remembered; each
 * open recenters so a panel saved on a larger screen does not open off-screen.
 */
export function useInspectDialogFrame() {
  const width = ref(INSPECT_FRAME_DEFAULT_WIDTH);
  const height = ref(INSPECT_FRAME_DEFAULT_HEIGHT);
  const left = ref(INSPECT_FRAME_MARGIN);
  const top = ref(INSPECT_FRAME_MARGIN);
  const resizing = ref(false);
  const edge = ref<InspectResizeEdge | null>(null);

  let startX = 0;
  let startY = 0;
  let startLeft = 0;
  let startTop = 0;
  let startWidth = 0;
  let startHeight = 0;

  const style = computed(() => ({
    width: `${width.value}px`,
    height: `${height.value}px`,
    left: `${left.value}px`,
    top: `${top.value}px`,
  }));

  function persist(): void {
    writeJson(INSPECT_FRAME_KEY, { width: width.value, height: height.value });
  }

  function place(): void {
    const stored = readFrame();
    const maxWidth = Math.max(INSPECT_FRAME_MIN_WIDTH, window.innerWidth - INSPECT_FRAME_MARGIN * 2);
    const maxHeight = Math.max(INSPECT_FRAME_MIN_HEIGHT, window.innerHeight - INSPECT_FRAME_MARGIN * 2);
    const nextWidth = clamp(stored.width, INSPECT_FRAME_MIN_WIDTH, maxWidth);
    const nextHeight = clamp(stored.height, INSPECT_FRAME_MIN_HEIGHT, maxHeight);
    width.value = nextWidth;
    height.value = nextHeight;
    left.value = Math.round((window.innerWidth - nextWidth) / 2);
    top.value = Math.round((window.innerHeight - nextHeight) / 2);
    clampInViewport();
  }

  function clampInViewport(): void {
    const maxWidth = Math.max(INSPECT_FRAME_MIN_WIDTH, window.innerWidth - INSPECT_FRAME_MARGIN * 2);
    const maxHeight = Math.max(INSPECT_FRAME_MIN_HEIGHT, window.innerHeight - INSPECT_FRAME_MARGIN * 2);
    const nextWidth = clamp(width.value, INSPECT_FRAME_MIN_WIDTH, maxWidth);
    const nextHeight = clamp(height.value, INSPECT_FRAME_MIN_HEIGHT, maxHeight);
    const maxLeft = Math.max(INSPECT_FRAME_MARGIN, window.innerWidth - INSPECT_FRAME_MARGIN - nextWidth);
    const maxTop = Math.max(INSPECT_FRAME_MARGIN, window.innerHeight - INSPECT_FRAME_MARGIN - nextHeight);
    width.value = nextWidth;
    height.value = nextHeight;
    left.value = clamp(left.value, INSPECT_FRAME_MARGIN, maxLeft);
    top.value = clamp(top.value, INSPECT_FRAME_MARGIN, maxTop);
  }

  function beginResize(next: InspectResizeEdge, clientX: number, clientY: number): void {
    resizing.value = true;
    edge.value = next;
    startX = clientX;
    startY = clientY;
    startLeft = left.value;
    startTop = top.value;
    startWidth = width.value;
    startHeight = height.value;
  }

  function moveResize(clientX: number, clientY: number): void {
    if (!resizing.value || edge.value === null) {
      return;
    }
    const dx = clientX - startX;
    const dy = clientY - startY;
    const current = edge.value;
    const east = current === "e" || current === "ne" || current === "se";
    const west = current === "w" || current === "nw" || current === "sw";
    const south = current === "s" || current === "se" || current === "sw";
    const north = current === "n" || current === "ne" || current === "nw";

    let nextLeft = startLeft;
    let nextTop = startTop;
    let nextWidth = startWidth;
    let nextHeight = startHeight;
    const startRight = startLeft + startWidth;
    const startBottom = startTop + startHeight;

    if (east) {
      const maxWidth = window.innerWidth - INSPECT_FRAME_MARGIN - startLeft;
      nextWidth = clamp(startWidth + dx, INSPECT_FRAME_MIN_WIDTH, maxWidth);
    }
    if (west) {
      const maxWidth = startRight - INSPECT_FRAME_MARGIN;
      nextWidth = clamp(startWidth - dx, INSPECT_FRAME_MIN_WIDTH, maxWidth);
      nextLeft = startRight - nextWidth;
    }
    if (south) {
      const maxHeight = window.innerHeight - INSPECT_FRAME_MARGIN - startTop;
      nextHeight = clamp(startHeight + dy, INSPECT_FRAME_MIN_HEIGHT, maxHeight);
    }
    if (north) {
      const maxHeight = startBottom - INSPECT_FRAME_MARGIN;
      nextHeight = clamp(startHeight - dy, INSPECT_FRAME_MIN_HEIGHT, maxHeight);
      nextTop = startBottom - nextHeight;
    }

    left.value = nextLeft;
    top.value = nextTop;
    width.value = nextWidth;
    height.value = nextHeight;
  }

  function endResize(): void {
    if (!resizing.value) {
      return;
    }
    resizing.value = false;
    edge.value = null;
    persist();
  }

  function reset(): void {
    const maxWidth = Math.max(INSPECT_FRAME_MIN_WIDTH, window.innerWidth - INSPECT_FRAME_MARGIN * 2);
    const maxHeight = Math.max(INSPECT_FRAME_MIN_HEIGHT, window.innerHeight - INSPECT_FRAME_MARGIN * 2);
    const nextWidth = clamp(INSPECT_FRAME_DEFAULT_WIDTH, INSPECT_FRAME_MIN_WIDTH, maxWidth);
    const nextHeight = clamp(INSPECT_FRAME_DEFAULT_HEIGHT, INSPECT_FRAME_MIN_HEIGHT, maxHeight);
    width.value = nextWidth;
    height.value = nextHeight;
    left.value = Math.round((window.innerWidth - nextWidth) / 2);
    top.value = Math.round((window.innerHeight - nextHeight) / 2);
    clampInViewport();
    persist();
  }

  function resizeBy(dx: number, dy: number): void {
    const maxWidth = window.innerWidth - INSPECT_FRAME_MARGIN - left.value;
    const maxHeight = window.innerHeight - INSPECT_FRAME_MARGIN - top.value;
    width.value = clamp(width.value + dx, INSPECT_FRAME_MIN_WIDTH, maxWidth);
    height.value = clamp(height.value + dy, INSPECT_FRAME_MIN_HEIGHT, maxHeight);
    persist();
  }

  return {
    width,
    height,
    left,
    top,
    resizing,
    edge,
    style,
    place,
    clampInViewport,
    beginResize,
    moveResize,
    endResize,
    reset,
    resizeBy,
  };
}

export function useInspectColumnWidths<K extends string>(
  storageKey: string,
  defaults: Record<K, number>,
  mins: Record<K, number>,
) {
  const widths = ref<Record<K, number>>(readWidths(storageKey, defaults, mins));
  const resizing = ref<K | null>(null);
  let startX = 0;
  let startW = 0;

  function persist(): void {
    writeJson(storageKey, widths.value);
  }

  function patch(id: K, px: number): void {
    widths.value = { ...widths.value, [id]: clamp(px, mins[id], INSPECT_COL_MAX_WIDTH) };
  }

  function beginResize(id: K, clientX: number): void {
    resizing.value = id;
    startX = clientX;
    startW = widths.value[id];
  }

  function moveResize(clientX: number): void {
    const id = resizing.value;
    if (id === null) {
      return;
    }
    patch(id, startW + (clientX - startX));
  }

  function endResize(): void {
    if (resizing.value === null) {
      return;
    }
    resizing.value = null;
    persist();
  }

  function reset(id: K): void {
    patch(id, defaults[id]);
    persist();
  }

  function resizeBy(id: K, delta: number): void {
    patch(id, widths.value[id] + delta);
    persist();
  }

  function sum(ids: readonly K[]): number {
    return ids.reduce((total, id) => total + widths.value[id], 0);
  }

  return {
    widths,
    resizing,
    beginResize,
    moveResize,
    endResize,
    reset,
    resizeBy,
    sum,
  };
}

export function useInspectProcWidths() {
  return useInspectColumnWidths(INSPECT_PROC_WIDTHS_KEY, PROC_WIDTH_DEFAULTS, PROC_WIDTH_MIN);
}

export function useInspectConnWidths() {
  return useInspectColumnWidths(INSPECT_CONN_WIDTHS_KEY, CONN_WIDTH_DEFAULTS, CONN_WIDTH_MIN);
}
