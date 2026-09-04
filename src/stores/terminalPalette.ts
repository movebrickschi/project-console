import { defineStore } from "pinia";
import { ref, watch } from "vue";

import {
  clonePaletteSettings,
  DEFAULT_TERMINAL_PALETTES_STATE,
  parseTerminalPalettesState,
  paletteSummary,
  TERMINAL_PALETTE_STORAGE_KEY,
  type TerminalPalette,
  type TerminalPaletteScope,
  type TerminalPaletteSettings,
  type TerminalPalettesState,
  type TerminalSchemeId,
} from "../utils/terminalPalette";

function readStored(): TerminalPalettesState {
  try {
    const raw = window.localStorage.getItem(TERMINAL_PALETTE_STORAGE_KEY);
    if (raw === null) {
      return {
        local: clonePaletteSettings(DEFAULT_TERMINAL_PALETTES_STATE.local),
        remote: clonePaletteSettings(DEFAULT_TERMINAL_PALETTES_STATE.remote),
      };
    }
    return parseTerminalPalettesState(JSON.parse(raw) as unknown);
  } catch {
    return {
      local: clonePaletteSettings(DEFAULT_TERMINAL_PALETTES_STATE.local),
      remote: clonePaletteSettings(DEFAULT_TERMINAL_PALETTES_STATE.remote),
    };
  }
}

function writeStored(state: TerminalPalettesState): void {
  try {
    window.localStorage.setItem(TERMINAL_PALETTE_STORAGE_KEY, JSON.stringify(state));
  } catch {
    // A locked-down store is not worth failing a click over.
  }
}

/** GUI-only xterm colours. Local console and SSH each keep their own scheme. */
export const useTerminalPaletteStore = defineStore("terminalPalette", () => {
  const palettes = ref<TerminalPalettesState>(readStored());

  watch(
    palettes,
    (current) => {
      writeStored(current);
    },
    { deep: true },
  );

  function settingsOf(scope: TerminalPaletteScope): TerminalPaletteSettings {
    return palettes.value[scope];
  }

  function replace(scope: TerminalPaletteScope, next: TerminalPaletteSettings): void {
    palettes.value = { ...palettes.value, [scope]: next };
  }

  function applyScheme(scope: TerminalPaletteScope, id: TerminalSchemeId): void {
    replace(scope, { ...settingsOf(scope), scheme: id });
  }

  function editAsCustom(scope: TerminalPaletteScope, base: TerminalPalette): void {
    replace(scope, { ...settingsOf(scope), scheme: "custom", custom: { ...base } });
  }

  function updateCustom(
    scope: TerminalPaletteScope,
    key: keyof TerminalPalette,
    value: string,
  ): void {
    const current = settingsOf(scope);
    if (current.scheme !== "custom" || current.custom === null) {
      return;
    }
    replace(scope, {
      ...current,
      scheme: "custom",
      custom: { ...current.custom, [key]: value },
    });
  }

  function setColorizeLogs(scope: TerminalPaletteScope, value: boolean): void {
    replace(scope, { ...settingsOf(scope), colorizeLogs: value });
  }

  function reset(scope: TerminalPaletteScope): void {
    replace(scope, clonePaletteSettings(DEFAULT_TERMINAL_PALETTES_STATE[scope]));
  }

  function summary(scope: TerminalPaletteScope): string {
    return paletteSummary(settingsOf(scope));
  }

  return {
    palettes,
    settingsOf,
    applyScheme,
    editAsCustom,
    updateCustom,
    setColorizeLogs,
    reset,
    summary,
  };
});
