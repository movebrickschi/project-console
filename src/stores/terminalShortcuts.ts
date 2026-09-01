import { defineStore } from "pinia";
import { ref, watch } from "vue";

import {
  DEFAULT_TERMINAL_SHORTCUTS,
  parseTerminalShortcuts,
  shortcutSummary,
  TERMINAL_SHORTCUTS_STORAGE_KEY,
  type TerminalShortcutSettings,
} from "../utils/terminalShortcuts";

function readStored(): TerminalShortcutSettings {
  try {
    const raw = window.localStorage.getItem(TERMINAL_SHORTCUTS_STORAGE_KEY);
    if (raw === null) {
      return { ...DEFAULT_TERMINAL_SHORTCUTS };
    }
    return parseTerminalShortcuts(JSON.parse(raw) as unknown);
  } catch {
    return { ...DEFAULT_TERMINAL_SHORTCUTS };
  }
}

function writeStored(settings: TerminalShortcutSettings): void {
  try {
    window.localStorage.setItem(TERMINAL_SHORTCUTS_STORAGE_KEY, JSON.stringify(settings));
  } catch {
    // A locked-down store is not worth failing a click over.
  }
}

/** GUI-only terminal bindings; the daemon has nothing to say about a mouse paste. */
export const useTerminalShortcutsStore = defineStore("terminalShortcuts", () => {
  const settings = ref<TerminalShortcutSettings>(readStored());

  watch(
    settings,
    (current) => {
      writeStored(current);
    },
    { deep: true },
  );

  function reset(): void {
    settings.value = { ...DEFAULT_TERMINAL_SHORTCUTS };
  }

  function summary(): string {
    return shortcutSummary(settings.value);
  }

  return { settings, reset, summary };
});
