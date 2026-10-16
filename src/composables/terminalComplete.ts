import { computed, onBeforeUnmount, ref, watch } from "vue";

import { api } from "../api/client";
import type { RemotePathEntry, SshSessionInfo, TerminalHistoryEntry } from "../api/generated";
import { useTerminalCompleteStore } from "../stores/terminalComplete";
import {
  acceptDelta,
  applyPtyInput,
  buildSuggestions,
  completeKeyAction,
  draftFromBuffer,
  emptyDraft,
  isCompleteNavKey,
  moveSelection,
  pathFitsCommand,
  pathLookup,
  placePopup,
  retainSelection,
  type CompleteItem,
  type DraftState,
  type PathLookup,
  type PopupAnchor,
} from "../utils/commandComplete";

const PATH_DEBOUNCE_MS = 180;
const HISTORY_AFTER_SUBMIT_MS = 400;
const DEFAULT_CELL = 16;

export interface CompleteTerminal {
  cols: number;
  rows: number;
  buffer: {
    active: {
      cursorX: number;
      cursorY: number;
      baseY: number;
      type: "normal" | "alternate";
      getLine(y: number): { translateToString(trimRight: boolean): string } | undefined;
    };
  };
  onCursorMove(listener: () => void): { dispose(): void };
}

export function useTerminalComplete(options: {
  session: () => SshSessionInfo;
  active: () => boolean;
  cwd: () => string | null;
  send: (data: string) => void;
}) {
  const store = useTerminalCompleteStore();

  const draft = ref<DraftState>(emptyDraft());
  const history = ref<TerminalHistoryEntry[]>([]);
  const paths = ref<RemotePathEntry[]>([]);
  const pathContext = ref<PathLookup | null>(null);
  const selected = ref(0);
  const dismissed = ref(false);
  const settingsOpen = ref(false);
  const anchor = ref<PopupAnchor>({ left: 16, top: 16, placement: "below" });
  const hostSize = ref({ width: 640, height: 360 });
  const cursor = ref({ x: 16, y: 16, cellHeight: DEFAULT_CELL });

  let pathTimer: number | null = null;
  let historyTimer: number | null = null;
  let pathQuery = "";
  /** Bumped per history load so a slow reply for the previous host is dropped. */
  let historySeq = 0;
  let wrapEl: HTMLElement | null = null;
  let hostEl: HTMLElement | null = null;
  let terminal: CompleteTerminal | null = null;
  let disposeCursor: (() => void) | null = null;
  let resizeObserver: ResizeObserver | null = null;

  const items = computed((): CompleteItem[] => {
    const settings = store.settings;
    if (!settings.enabled || !draft.value.tracking || dismissed.value) {
      return [];
    }
    return buildSuggestions({
      draft: draft.value.text,
      history: history.value,
      paths: paths.value,
      includeHistory: settings.history,
      includeFlags: settings.flags,
      includePaths: settings.paths,
      ...(pathContext.value === null
        ? {}
        : {
            pathMode: pathContext.value.mode,
            pathRelative: pathContext.value.relative,
            operandKind: pathContext.value.kind,
          }),
    });
  });

  const selectedItem = computed(() => items.value[selected.value] ?? null);

  const open = computed(
    () =>
      store.settings.enabled &&
      options.active() &&
      options.session().state === "connected" &&
      draft.value.tracking &&
      draft.value.text.length > 0 &&
      items.value.length > 0 &&
      !dismissed.value,
  );

  watch(items, (next, previous) => {
    selected.value = retainSelection(next, previous?.[selected.value]?.id ?? null);
  });

  watch(
    () => options.session().hostId,
    () => {
      void loadHistory();
    },
    { immediate: true },
  );

  watch(
    () => [draft.value.text, options.cwd()] as const,
    ([text]) => {
      schedulePaths(text);
    },
  );

  async function loadHistory(): Promise<void> {
    historySeq += 1;
    const seq = historySeq;
    try {
      const result = await api.listTerminalHistory({
        hostId: options.session().hostId,
        kind: "command",
        query: null,
        limit: 400,
      });
      if (seq === historySeq) {
        history.value = result.items;
      }
    } catch {
      if (seq === historySeq) {
        history.value = [];
      }
    }
  }

  function scheduleHistoryRefresh(): void {
    if (historyTimer !== null) {
      window.clearTimeout(historyTimer);
    }
    historyTimer = window.setTimeout(() => {
      historyTimer = null;
      void loadHistory();
    }, HISTORY_AFTER_SUBMIT_MS);
  }

  function schedulePaths(text: string): void {
    if (pathTimer !== null) {
      window.clearTimeout(pathTimer);
      pathTimer = null;
    }
    const lookup = pathLookup(text, options.cwd());
    pathContext.value = lookup;
    if (lookup === null || !store.settings.paths || !store.settings.enabled) {
      paths.value = [];
      pathQuery = "";
      return;
    }
    const dir = resolveListDir(lookup.dir, options.cwd());
    const query = `${dir}\n${lookup.prefix}\n${lookup.mode}\n${lookup.kind}`;
    pathTimer = window.setTimeout(() => {
      pathTimer = null;
      void loadPaths(dir, lookup.prefix, lookup.kind, query);
    }, PATH_DEBOUNCE_MS);
  }

  function resolveListDir(dir: string, cwd: string | null): string {
    if (dir.startsWith("/") || dir.startsWith("~")) {
      return dir;
    }
    const base = cwd === null || cwd === "" ? "~" : cwd.replace(/\/$/u, "");
    if (dir === "." || dir === "") {
      return base;
    }
    const rest = dir.startsWith("./") ? dir.slice(2) : dir;
    return `${base}/${rest}`;
  }

  async function loadPaths(
    dir: string,
    prefix: string,
    kind: PathLookup["kind"],
    query: string,
  ): Promise<void> {
    const session = options.session();
    if (session.state !== "connected") {
      // Without this the previous directory's entries kept being suggested.
      pathQuery = "";
      paths.value = [];
      return;
    }
    pathQuery = query;
    try {
      const result = await api.listHostPaths({ sessionId: session.id, path: dir });
      if (pathQuery !== query) {
        return;
      }
      const needle = prefix.toLowerCase();
      paths.value = result.entries
        .filter((entry) => needle === "" || entry.name.toLowerCase().startsWith(needle))
        .filter((entry) => pathFitsCommand(entry, kind))
        .slice(0, 80);
    } catch {
      if (pathQuery === query) {
        paths.value = [];
      }
    }
  }

  function rebuildFromData(data: string): void {
    const previous = draft.value.text;
    const next = applyPtyInput(draft.value, data);
    draft.value = next;
    dismissed.value = false;
    settingsOpen.value = false;
    if (previous.length > 0 && next.text === "" && next.tracking) {
      scheduleHistoryRefresh();
    }
    if (!next.tracking) {
      paths.value = [];
    }
  }

  function isAlternateScreen(): boolean {
    return terminal?.buffer.active.type === "alternate";
  }

  function handleData(data: string): void {
    if (isAlternateScreen()) {
      draft.value = { text: "", tracking: false };
      return;
    }
    rebuildFromData(data);
  }

  function syncFromBuffer(): void {
    if (terminal === null) {
      return;
    }
    if (isAlternateScreen()) {
      draft.value = { text: "", tracking: false };
      return;
    }
    const extracted = draftFromBuffer(terminal.buffer.active);
    if (extracted === null) {
      return;
    }
    if (!draft.value.tracking) {
      draft.value = { text: extracted, tracking: extracted.length > 0 };
      dismissed.value = false;
    }
  }

  function measure(): void {
    if (wrapEl === null) {
      return;
    }
    const wrapRect = wrapEl.getBoundingClientRect();
    hostSize.value = { width: wrapRect.width, height: wrapRect.height };
    if (terminal === null) {
      return;
    }
    const cols = Math.max(terminal.cols, 1);
    const rows = Math.max(terminal.rows, 1);
    const screen =
      hostEl?.querySelector<HTMLElement>(".xterm-screen") ??
      hostEl?.querySelector<HTMLElement>(".xterm-rows");
    const screenRect = screen?.getBoundingClientRect();
    const cellWidth = screenRect === undefined ? wrapRect.width / cols : screenRect.width / cols;
    const cellHeight =
      screenRect === undefined ? wrapRect.height / rows : screenRect.height / rows;
    const originX = screenRect === undefined ? 0 : screenRect.left - wrapRect.left;
    const originY = screenRect === undefined ? 0 : screenRect.top - wrapRect.top;
    cursor.value = {
      x: originX + terminal.buffer.active.cursorX * cellWidth,
      y: originY + (terminal.buffer.active.cursorY + 1) * cellHeight,
      cellHeight: cellHeight > 0 ? cellHeight : DEFAULT_CELL,
    };
  }

  function layout(popupWidth: number, popupHeight: number): void {
    measure();
    anchor.value = placePopup({
      cursorX: cursor.value.x,
      cursorY: cursor.value.y,
      cellHeight: cursor.value.cellHeight,
      hostWidth: hostSize.value.width,
      hostHeight: hostSize.value.height,
      popupWidth,
      popupHeight,
    });
  }

  function accept(item?: CompleteItem): void {
    const target = item ?? items.value[selected.value];
    if (target === undefined) {
      return;
    }
    const { send, nextDraft } = acceptDelta(draft.value.text, target);
    draft.value = { text: nextDraft, tracking: true };
    dismissed.value = false;
    settingsOpen.value = false;
    if (send.length > 0) {
      options.send(send);
    }
  }

  function close(): void {
    dismissed.value = true;
    settingsOpen.value = false;
  }

  function toggleSettings(): void {
    settingsOpen.value = !settingsOpen.value;
  }

  function hover(index: number): void {
    if (index >= 0 && index < items.value.length) {
      selected.value = index;
    }
  }

  function handleKey(event: KeyboardEvent): boolean {
    if (open.value && isCompleteNavKey(event.key) && event.type !== "keydown") {
      event.preventDefault();
      return false;
    }
    if (settingsOpen.value && event.type === "keydown" && event.key === "Escape") {
      event.preventDefault();
      settingsOpen.value = false;
      return false;
    }
    const action = completeKeyAction(event, open.value);
    if (action === null) {
      return true;
    }
    event.preventDefault();
    if (action === "up") {
      selected.value = moveSelection(items.value.length, selected.value, -1);
    } else if (action === "down") {
      selected.value = moveSelection(items.value.length, selected.value, 1);
    } else if (action === "accept") {
      accept();
    } else {
      close();
    }
    return false;
  }

  function attach(nextTerminal: CompleteTerminal, wrap: HTMLElement, host: HTMLElement): () => void {
    detach();
    terminal = nextTerminal;
    wrapEl = wrap;
    hostEl = host;
    const cursorMove = nextTerminal.onCursorMove(() => {
      syncFromBuffer();
      measure();
    });
    disposeCursor = () => cursorMove.dispose();
    resizeObserver = new ResizeObserver(() => measure());
    resizeObserver.observe(wrap);
    measure();
    return detach;
  }

  function detach(): void {
    disposeCursor?.();
    disposeCursor = null;
    resizeObserver?.disconnect();
    resizeObserver = null;
    terminal = null;
    wrapEl = null;
    hostEl = null;
  }

  onBeforeUnmount(() => {
    if (pathTimer !== null) {
      window.clearTimeout(pathTimer);
    }
    if (historyTimer !== null) {
      window.clearTimeout(historyTimer);
    }
    detach();
  });

  return {
    open,
    items,
    selected,
    selectedItem,
    anchor,
    hostSize,
    cursor,
    settingsOpen,
    handleData,
    handleKey,
    accept,
    hover,
    close,
    toggleSettings,
    layout,
    attach,
    loadHistory,
  };
}
