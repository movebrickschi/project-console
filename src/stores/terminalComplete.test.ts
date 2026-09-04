import { flushPromises } from "@vue/test-utils";
import { createPinia, setActivePinia } from "pinia";
import { beforeEach, describe, expect, it } from "vitest";

import {
  DEFAULT_TERMINAL_COMPLETE,
  TERMINAL_COMPLETE_STORAGE_KEY,
  parseTerminalComplete,
  useTerminalCompleteStore,
} from "./terminalComplete";

function launch() {
  setActivePinia(createPinia());
  return useTerminalCompleteStore();
}

describe("parseTerminalComplete", () => {
  it("fills defaults for missing or garbage input", () => {
    expect(parseTerminalComplete(null)).toEqual(DEFAULT_TERMINAL_COMPLETE);
    expect(parseTerminalComplete("nope")).toEqual(DEFAULT_TERMINAL_COMPLETE);
    expect(parseTerminalComplete({ enabled: "yes" })).toEqual(DEFAULT_TERMINAL_COMPLETE);
  });

  it("keeps recognised booleans", () => {
    expect(parseTerminalComplete({ enabled: false, paths: false })).toEqual({
      ...DEFAULT_TERMINAL_COMPLETE,
      enabled: false,
      paths: false,
    });
  });
});

describe("terminalComplete store", () => {
  beforeEach(() => {
    window.localStorage.clear();
  });

  it("starts enabled and remembers a change", async () => {
    const first = launch();
    expect(first.settings).toEqual(DEFAULT_TERMINAL_COMPLETE);
    first.settings.enabled = false;
    first.settings.flags = false;
    await flushPromises();

    const second = launch();
    expect(second.settings.enabled).toBe(false);
    expect(second.settings.flags).toBe(false);
    expect(window.localStorage.getItem(TERMINAL_COMPLETE_STORAGE_KEY)).toContain("enabled");
  });

  it("resets to the defaults", async () => {
    const store = launch();
    store.settings.enabled = false;
    await flushPromises();
    store.reset();
    await flushPromises();
    expect(store.settings).toEqual(DEFAULT_TERMINAL_COMPLETE);
  });

  it("ignores a corrupt stored payload", () => {
    window.localStorage.setItem(TERMINAL_COMPLETE_STORAGE_KEY, "{not json");
    const store = launch();
    expect(store.settings).toEqual(DEFAULT_TERMINAL_COMPLETE);
  });
});
