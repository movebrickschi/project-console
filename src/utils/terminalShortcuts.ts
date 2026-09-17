/** SSH terminal copy / paste / interrupt bindings. All flags may combine. */
export interface TerminalShortcutSettings {
  /** Drag-selecting text writes it to the clipboard. */
  copyOnSelect: boolean;
  /** Ctrl+Shift+C copies the current selection. */
  copyOnCtrlShiftC: boolean;
  /** Ctrl+C copies when there is a selection; otherwise it may interrupt. */
  copyOnCtrlC: boolean;
  /** Right-click pastes clipboard text into the PTY. */
  pasteOnRightClick: boolean;
  /** Ctrl+Shift+V pastes. */
  pasteOnCtrlShiftV: boolean;
  /** Ctrl+V pastes (takes Ctrl+V away from the remote, e.g. vim). */
  pasteOnCtrlV: boolean;
  /** Middle-click pastes. */
  pasteOnMiddleClick: boolean;
  /** Ctrl+C sends SIGINT to the remote unless a copy binding consumed it. */
  ctrlCInterrupt: boolean;
}

export const DEFAULT_TERMINAL_SHORTCUTS: TerminalShortcutSettings = {
  copyOnSelect: true,
  copyOnCtrlShiftC: false,
  copyOnCtrlC: false,
  pasteOnRightClick: true,
  pasteOnCtrlShiftV: false,
  pasteOnCtrlV: false,
  pasteOnMiddleClick: false,
  ctrlCInterrupt: true,
};

export const TERMINAL_SHORTCUTS_STORAGE_KEY = "console.terminal.shortcuts";

const BOOLEAN_KEYS = [
  "copyOnSelect",
  "copyOnCtrlShiftC",
  "copyOnCtrlC",
  "pasteOnRightClick",
  "pasteOnCtrlShiftV",
  "pasteOnCtrlV",
  "pasteOnMiddleClick",
  "ctrlCInterrupt",
] as const satisfies ReadonlyArray<keyof TerminalShortcutSettings>;

/** Fills missing or invalid fields from the defaults instead of failing. */
export function parseTerminalShortcuts(raw: unknown): TerminalShortcutSettings {
  const source = raw !== null && typeof raw === "object" ? (raw as Record<string, unknown>) : {};
  const settings = { ...DEFAULT_TERMINAL_SHORTCUTS };
  for (const key of BOOLEAN_KEYS) {
    if (typeof source[key] === "boolean") {
      settings[key] = source[key];
    }
  }
  return settings;
}

export function shortcutSummary(settings: TerminalShortcutSettings): string {
  const copy = settings.copyOnSelect
    ? "选中即复制"
    : settings.copyOnCtrlShiftC
      ? "Ctrl+Shift+C 复制"
      : settings.copyOnCtrlC
        ? "Ctrl+C 复制"
        : "未设置复制";
  const paste = settings.pasteOnRightClick
    ? "右击粘贴"
    : settings.pasteOnCtrlShiftV
      ? "Ctrl+Shift+V 粘贴"
      : settings.pasteOnCtrlV
        ? "Ctrl+V 粘贴"
        : settings.pasteOnMiddleClick
          ? "中键粘贴"
          : "未设置粘贴";
  const parts = [copy, paste];
  if (settings.ctrlCInterrupt) {
    parts.push("Ctrl+C 中断");
  }
  return parts.join(" · ");
}

export type KeyShortcutAction = "copy" | "paste" | "swallow" | "find";

interface KeyLike {
  ctrlKey: boolean;
  metaKey: boolean;
  altKey: boolean;
  shiftKey: boolean;
  key: string;
  code: string;
}

interface MouseLike {
  button: number;
  type: string;
}

function hasCtrl(event: KeyLike, shift: boolean): boolean {
  return event.ctrlKey && !event.metaKey && !event.altKey && event.shiftKey === shift;
}

function isLetter(event: KeyLike, code: "KeyC" | "KeyV" | "KeyF" | "KeyG", letter: "c" | "v" | "f" | "g"): boolean {
  return event.code === code || event.key.toLowerCase() === letter;
}

/** Ctrl/Cmd+F. Also matches the C0 byte xterm may report on keypress. */
export function isFindShortcut(event: KeyLike): boolean {
  if (event.altKey || event.shiftKey || !(event.ctrlKey || event.metaKey)) {
    return false;
  }
  return isLetter(event, "KeyF", "f") || event.key === "\x06";
}

/** F3 or Ctrl/Cmd+G. Shift means previous. */
export function isFindNextShortcut(event: KeyLike): boolean {
  if (event.key === "F3") {
    return true;
  }
  if (event.altKey || !(event.ctrlKey || event.metaKey)) {
    return false;
  }
  return isLetter(event, "KeyG", "g");
}

/**
 * What a keydown should do. `null` means leave the event to xterm — that is
 * how Ctrl+C still reaches the PTY as SIGINT.
 */
export function shortcutActionForKey(
  event: KeyLike,
  settings: TerminalShortcutSettings,
  hasSelection: boolean,
): KeyShortcutAction | null {
  if (hasCtrl(event, false) && isLetter(event, "KeyC", "c")) {
    if (settings.copyOnCtrlC && hasSelection) {
      return "copy";
    }
    if (!settings.ctrlCInterrupt) {
      return "swallow";
    }
    return null;
  }
  if (hasCtrl(event, true) && isLetter(event, "KeyC", "c")) {
    return settings.copyOnCtrlShiftC ? "copy" : null;
  }
  if (hasCtrl(event, false) && isLetter(event, "KeyV", "v")) {
    return settings.pasteOnCtrlV ? "paste" : null;
  }
  if (hasCtrl(event, true) && isLetter(event, "KeyV", "v")) {
    return settings.pasteOnCtrlShiftV ? "paste" : null;
  }
  if (isFindShortcut(event)) {
    return "find";
  }
  return null;
}

/** Right-click and middle-click paste; anything else is left alone. */
export function shortcutActionForMouse(
  event: MouseLike,
  settings: TerminalShortcutSettings,
): "paste" | "prevent-menu" | null {
  if (event.type === "contextmenu" || event.button === 2) {
    if (settings.pasteOnRightClick) {
      return "paste";
    }
    return "prevent-menu";
  }
  if (event.button === 1 && settings.pasteOnMiddleClick) {
    return "paste";
  }
  return null;
}

/** The slice of xterm `Terminal` the bindings actually touch. */
export interface TerminalShortcutTarget {
  getSelection(): string;
  hasSelection(): boolean;
  clearSelection(): void;
  paste(data: string): void;
  onSelectionChange(listener: () => void): { dispose(): void };
  attachCustomKeyEventHandler(handler: (event: KeyboardEvent) => boolean): void;
}

export interface TerminalShortcutBindings {
  settings: () => TerminalShortcutSettings;
  writeClipboard: (text: string) => Promise<boolean>;
  readClipboard: () => Promise<string | null>;
  /** The clipboard yielded no text, so nothing was pasted. */
  onPasteFailed?: () => void;
  /**
   * Runs first. Return false to swallow the key before copy/paste bindings
   * and xterm see it — used by the in-terminal complete overlay.
   */
  beforeKey?: (event: KeyboardEvent) => boolean;
  /** Opens the terminal find bar. Ctrl+F is never forwarded to the PTY. */
  onFind?: () => void;
}

/**
 * Wires copy-on-select, mouse paste and the key bindings onto an open terminal.
 * Returns a disposer that undoes DOM listeners; the xterm key handler dies with
 * the terminal itself.
 */
export function bindTerminalShortcuts(
  terminal: TerminalShortcutTarget,
  host: HTMLElement,
  bindings: TerminalShortcutBindings,
): () => void {
  const copySelection = (): boolean => {
    const text = terminal.getSelection();
    if (text.length === 0) {
      return false;
    }
    void bindings.writeClipboard(text);
    return true;
  };

  const pasteClipboard = (): void => {
    void bindings.readClipboard().then((text) => {
      if (text === null) {
        bindings.onPasteFailed?.();
        return;
      }
      if (text.length > 0) {
        terminal.paste(text);
      }
    });
  };

  const selectionDisposable = terminal.onSelectionChange(() => {
    if (bindings.settings().copyOnSelect) {
      copySelection();
    }
  });

  terminal.attachCustomKeyEventHandler((event) => {
    if (bindings.beforeKey?.(event) === false) {
      return false;
    }
    if (isFindShortcut(event)) {
      event.preventDefault();
      if (event.type === "keydown") {
        bindings.onFind?.();
      }
      return false;
    }
    if (event.type !== "keydown") {
      return true;
    }
    const action = shortcutActionForKey(event, bindings.settings(), terminal.hasSelection());
    if (action === "copy") {
      event.preventDefault();
      if (copySelection() && hasCtrl(event, false)) {
        terminal.clearSelection();
      }
      return false;
    }
    if (action === "paste") {
      event.preventDefault();
      pasteClipboard();
      return false;
    }
    if (action === "swallow") {
      event.preventDefault();
      return false;
    }
    return true;
  });

  const onContextMenu = (event: MouseEvent): void => {
    const action = shortcutActionForMouse(event, bindings.settings());
    if (action === null) {
      return;
    }
    event.preventDefault();
    if (action === "paste") {
      pasteClipboard();
    }
  };

  const onMouseDown = (event: MouseEvent): void => {
    if (shortcutActionForMouse(event, bindings.settings()) !== "paste" || event.button !== 1) {
      return;
    }
    event.preventDefault();
    pasteClipboard();
  };

  host.addEventListener("contextmenu", onContextMenu);
  host.addEventListener("mousedown", onMouseDown);

  return () => {
    selectionDisposable.dispose();
    host.removeEventListener("contextmenu", onContextMenu);
    host.removeEventListener("mousedown", onMouseDown);
  };
}
