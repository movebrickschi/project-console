import { flushPromises } from "@vue/test-utils";
import { afterEach, describe, expect, it, vi } from "vitest";

import { installFakeHost } from "../test/harness";
import { useConnectionStore } from "./connection";
import { useUiStore } from "./ui";

describe("connection store", () => {
  afterEach(() => {
    vi.useRealTimers();
  });

  it("retries the global event subscription after a failure and reports it once", async () => {
    vi.useFakeTimers();
    let failures = 2;
    const host = installFakeHost({
      "events.subscribe": () => {
        if (failures > 0) {
          failures -= 1;
          throw { code: -32000, message: "daemon busy" };
        }
        return { subscriptionId: "sub-global" };
      },
    });
    const connection = useConnectionStore();
    const ui = useUiStore();
    const reportError = vi.spyOn(ui, "reportError");
    await connection.initialize();
    await flushPromises();
    expect(connection.subscriptionId).toBeNull();
    expect(reportError).toHaveBeenCalledTimes(1);

    await vi.advanceTimersByTimeAsync(1_000);
    await vi.advanceTimersByTimeAsync(2_000);
    await flushPromises();
    expect(connection.subscriptionId).toBe("sub-global");
    expect(host.calls.filter((call) => call.method === "events.subscribe")).toHaveLength(3);
    expect(reportError).toHaveBeenCalledTimes(1);
  });
});