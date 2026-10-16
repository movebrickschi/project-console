import { describe, expect, it } from "vitest";

import { installFakeHost, sampleHost } from "../test/harness";
import { useConnectionStore } from "./connection";
import { useHostsStore } from "./hosts";

describe("hosts store", () => {
  it("ignores a slow reply for an older search", async () => {
    let releaseOld: () => void = () => {};
    const oldGate = new Promise<void>((resolve) => {
      releaseOld = resolve;
    });
    installFakeHost({
      "events.subscribe": () => ({ subscriptionId: "sub-1" }),
      "hosts.list": async (params: { query: string | null }) => {
        if (params.query === "old") {
          await oldGate;
          return { items: [sampleHost({ id: "host-old", name: "old" })] };
        }
        return { items: [sampleHost({ id: "host-new", name: "new" })] };
      },
    });
    await useConnectionStore().initialize();
    const store = useHostsStore();
    store.query = "old";
    const slow = store.refresh();
    store.query = "new";
    await store.refresh();
    releaseOld();
    await slow;
    expect(store.items.map((host) => host.id)).toEqual(["host-new"]);
    expect(store.loading).toBe(false);
  });
});