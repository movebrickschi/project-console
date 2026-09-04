import { defineStore } from "pinia";
import { ref, watch } from "vue";

export interface TerminalCompleteSettings {
  enabled: boolean;
  history: boolean;
  flags: boolean;
  paths: boolean;
}

export const DEFAULT_TERMINAL_COMPLETE: TerminalCompleteSettings = {
  enabled: true,
  history: true,
  flags: true,
  paths: true,
};

export const TERMINAL_COMPLETE_STORAGE_KEY = "console.terminal.complete";

const BOOLEAN_KEYS = ["enabled", "history", "flags", "paths"] as const satisfies ReadonlyArray<
  keyof TerminalCompleteSettings
>;

export function parseTerminalComplete(raw: unknown): TerminalCompleteSettings {
  const source = raw !== null && typeof raw === "object" ? (raw as Record<string, unknown>) : {};
  const settings = { ...DEFAULT_TERMINAL_COMPLETE };
  for (const key of BOOLEAN_KEYS) {
    if (typeof source[key] === "boolean") {
      settings[key] = source[key];
    }
  }
  return settings;
}

function readStored(): TerminalCompleteSettings {
  try {
    const raw = window.localStorage.getItem(TERMINAL_COMPLETE_STORAGE_KEY);
    if (raw === null) {
      return { ...DEFAULT_TERMINAL_COMPLETE };
    }
    return parseTerminalComplete(JSON.parse(raw) as unknown);
  } catch {
    return { ...DEFAULT_TERMINAL_COMPLETE };
  }
}

function writeStored(settings: TerminalCompleteSettings): void {
  try {
    window.localStorage.setItem(TERMINAL_COMPLETE_STORAGE_KEY, JSON.stringify(settings));
  } catch {
    // A locked-down store is not worth failing a click over.
  }
}

/** GUI-only overlay; the daemon already records history on its own. */
export const useTerminalCompleteStore = defineStore("terminalComplete", () => {
  const settings = ref<TerminalCompleteSettings>(readStored());

  watch(
    settings,
    (current) => {
      writeStored(current);
    },
    { deep: true },
  );

  function reset(): void {
    settings.value = { ...DEFAULT_TERMINAL_COMPLETE };
  }

  return { settings, reset };
});
