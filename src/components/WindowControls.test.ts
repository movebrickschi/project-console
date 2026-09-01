import { flushPromises, mount } from "@vue/test-utils";
import { beforeEach, describe, expect, it } from "vitest";

import { resetWindow, windowCalls } from "../test/tauri-window";
import WindowControls from "./WindowControls.vue";

describe("WindowControls", () => {
  beforeEach(() => {
    resetWindow();
    Object.defineProperty(window, "__TAURI_INTERNALS__", {
      configurable: true,
      writable: true,
      value: {},
    });
  });

  it("minimizes, toggles maximize, and closes", async () => {
    const wrapper = mount(WindowControls);
    await flushPromises();

    await wrapper.get('[aria-label="最小化"]').trigger("click");
    await wrapper.get('[aria-label="最大化"]').trigger("click");
    await flushPromises();
    expect(wrapper.find('[aria-label="还原"]').exists()).toBe(true);
    await wrapper.get('[aria-label="关闭"]').trigger("click");
    await flushPromises();

    expect(windowCalls().filter((call) => call !== "isMaximized")).toEqual([
      "minimize",
      "toggleMaximize",
      "close",
    ]);
  });
});
