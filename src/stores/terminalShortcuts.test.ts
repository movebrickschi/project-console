import { flushPromises } from "@vue/test-utils";
import { createPinia, setActivePinia } from "pinia";
import { beforeEach, describe, expect, it } from "vitest";

import {
  DEFAULT_TERMINAL_SHORTCUTS,
  TERMINAL_SHORTCUTS_STORAGE_KEY,
} from "../utils/terminalShortcuts";
import { useTerminalShortcutsStore } from "./terminalShortcuts";

function launch() {
  setActivePinia(createPinia());
  return useTerminalShortcutsStore();
}

describe("terminalShortcuts store", () => {
  beforeEach(() => {
    window.localStorage.clear();
  });

  it("starts from the PuTTY-style defaults", () => {
    const store = launch();
    expect(store.settings).toEqual(DEFAULT_TERMINAL_SHORTCUTS);
    expect(store.summary()).toBe("选中即复制 · 右击粘贴 · Ctrl+C 中断");
  });

  it("remembers a change for the next launch", async () => {
    const first = launch();
    first.settings.copyOnSelect = false;
    first.settings.copyOnCtrlShiftC = true;
    first.settings.pasteOnRightClick = false;
    first.settings.pasteOnCtrlShiftV = true;
    await flushPromises();

    const second = launch();
    expect(second.settings.copyOnSelect).toBe(false);
    expect(second.settings.copyOnCtrlShiftC).toBe(true);
    expect(second.settings.pasteOnRightClick).toBe(false);
    expect(second.settings.pasteOnCtrlShiftV).toBe(true);
    expect(window.localStorage.getItem(TERMINAL_SHORTCUTS_STORAGE_KEY)).toContain("copyOnCtrlShiftC");
  });

  it("resets to the defaults and writes that back", async () => {
    const store = launch();
    store.settings.ctrlCInterrupt = false;
    await flushPromises();
    store.reset();
    await flushPromises();
    expect(store.settings).toEqual(DEFAULT_TERMINAL_SHORTCUTS);
    expect(JSON.parse(window.localStorage.getItem(TERMINAL_SHORTCUTS_STORAGE_KEY) ?? "{}")).toEqual(
      DEFAULT_TERMINAL_SHORTCUTS,
    );
  });

  it("ignores a corrupt stored payload instead of crashing", () => {
    window.localStorage.setItem(TERMINAL_SHORTCUTS_STORAGE_KEY, "{not json");
    const store = launch();
    expect(store.settings).toEqual(DEFAULT_TERMINAL_SHORTCUTS);
  });
});
