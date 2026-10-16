import { describe, expect, it } from "vitest";

import { installFakeHost, sampleSettings } from "../test/harness";
import { useConnectionStore } from "./connection";
import { useSettingsStore } from "./settings";

describe("settings store", () => {
  it("lets a second caller wait for the load already in flight", async () => {
    let release: () => void = () => {};
    const gate = new Promise<void>((resolve) => {
      release = resolve;
    });
    const host = installFakeHost({
      "events.subscribe": () => ({ subscriptionId: "sub-1" }),
      "settings.get": async () => {
        await gate;
        return { settings: sampleSettings() };
      },
    });
    await useConnectionStore().initialize();
    const store = useSettingsStore();
    const first = store.ensureLoaded();
    const second = store.ensureLoaded();
    release();
    await second;
    expect(store.settings).not.toBeNull();
    await first;
    expect(host.calls.filter((call) => call.method === "settings.get").length).toBeLessThanOrEqual(2);
  });
});