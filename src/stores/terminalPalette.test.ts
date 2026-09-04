import { flushPromises } from "@vue/test-utils";
import { createPinia, setActivePinia } from "pinia";
import { beforeEach, describe, expect, it } from "vitest";

import {
  DEFAULT_TERMINAL_PALETTE_SETTINGS,
  NAMED_PALETTES,
  TERMINAL_PALETTE_STORAGE_KEY,
} from "../utils/terminalPalette";
import { useTerminalPaletteStore } from "./terminalPalette";

function launch() {
  setActivePinia(createPinia());
  return useTerminalPaletteStore();
}

describe("terminalPalette store", () => {
  beforeEach(() => {
    window.localStorage.clear();
  });

  it("starts following the app theme on both workspaces", () => {
    const store = launch();
    expect(store.settingsOf("local")).toEqual(DEFAULT_TERMINAL_PALETTE_SETTINGS);
    expect(store.settingsOf("remote")).toEqual(DEFAULT_TERMINAL_PALETTE_SETTINGS);
    expect(store.summary("local")).toBe("跟随界面");
    expect(store.summary("remote")).toBe("跟随界面");
  });

  it("remembers a named scheme for the next launch", async () => {
    const first = launch();
    first.applyScheme("local", "powershell");
    await flushPromises();

    const second = launch();
    expect(second.settingsOf("local").scheme).toBe("powershell");
    expect(second.settingsOf("remote").scheme).toBe("app");
    expect(window.localStorage.getItem(TERMINAL_PALETTE_STORAGE_KEY)).toContain("powershell");
    expect(second.summary("local")).toBe("PowerShell 蓝");
  });

  it("keeps SSH and local schemes independent", async () => {
    const store = launch();
    store.applyScheme("remote", "tango");
    store.applyScheme("local", "campbell");
    await flushPromises();

    expect(store.settingsOf("remote").scheme).toBe("tango");
    expect(store.settingsOf("local").scheme).toBe("campbell");
  });

  it("migrates a legacy shared blob onto both workspaces", () => {
    window.localStorage.setItem(
      TERMINAL_PALETTE_STORAGE_KEY,
      JSON.stringify({ scheme: "dracula", custom: null }),
    );
    const store = launch();
    expect(store.settingsOf("local").scheme).toBe("dracula");
    expect(store.settingsOf("remote").scheme).toBe("dracula");
  });

  it("forks a custom palette and writes colour edits", async () => {
    const store = launch();
    store.setColorizeLogs("remote", false);
    store.editAsCustom("remote", NAMED_PALETTES.campbell);
    store.updateCustom("remote", "red", "#FF00AA");
    await flushPromises();

    expect(store.settingsOf("remote").scheme).toBe("custom");
    expect(store.settingsOf("remote").custom?.red).toBe("#FF00AA");
    expect(store.settingsOf("remote").custom?.background).toBe(NAMED_PALETTES.campbell.background);
    expect(store.settingsOf("remote").colorizeLogs).toBe(false);
    expect(store.settingsOf("local").scheme).toBe("app");
  });

  it("ignores colour edits until a custom fork exists", () => {
    const store = launch();
    store.updateCustom("local", "red", "#FF00AA");
    expect(store.settingsOf("local")).toEqual(DEFAULT_TERMINAL_PALETTE_SETTINGS);
  });

  it("remembers log colouring per workspace", async () => {
    const store = launch();
    store.setColorizeLogs("remote", false);
    await flushPromises();

    expect(store.settingsOf("remote").colorizeLogs).toBe(false);
    expect(store.settingsOf("local").colorizeLogs).toBe(true);

    const again = launch();
    expect(again.settingsOf("remote").colorizeLogs).toBe(false);
    expect(again.settingsOf("local").colorizeLogs).toBe(true);
  });

  it("resets one workspace without touching the other", async () => {
    const store = launch();
    store.applyScheme("remote", "dracula");
    store.applyScheme("local", "nord");
    await flushPromises();
    store.reset("remote");
    await flushPromises();
    expect(store.settingsOf("remote")).toEqual(DEFAULT_TERMINAL_PALETTE_SETTINGS);
    expect(store.settingsOf("local").scheme).toBe("nord");
  });

  it("ignores a corrupt stored payload instead of crashing", () => {
    window.localStorage.setItem(TERMINAL_PALETTE_STORAGE_KEY, "{not json");
    const store = launch();
    expect(store.settingsOf("local")).toEqual(DEFAULT_TERMINAL_PALETTE_SETTINGS);
    expect(store.settingsOf("remote")).toEqual(DEFAULT_TERMINAL_PALETTE_SETTINGS);
  });
});
