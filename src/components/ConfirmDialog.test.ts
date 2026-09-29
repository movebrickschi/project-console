import { mount } from "@vue/test-utils";
import { describe, expect, it } from "vitest";

import ConfirmDialog from "./ConfirmDialog.vue";

describe("ConfirmDialog", () => {
  it("ignores Escape and overlay click while busy", async () => {
    const wrapper = mount(ConfirmDialog, {
      props: {
        open: true,
        title: "删除",
        message: "确认？",
        busy: true,
      },
      attachTo: document.body,
    });

    document.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
    await wrapper.get(".overlay").trigger("click");
    expect(wrapper.emitted("cancel")).toBeUndefined();
    wrapper.unmount();
  });

  it("focuses Cancel when danger is set", async () => {
    const wrapper = mount(ConfirmDialog, {
      props: {
        open: true,
        title: "删除",
        message: "确认？",
        danger: true,
      },
      attachTo: document.body,
    });

    await new Promise((resolve) => window.setTimeout(resolve, 0));
    const cancel = wrapper.findAll("button.button")[0]?.element as HTMLButtonElement;
    expect(document.activeElement).toBe(cancel);
    wrapper.unmount();
  });
});
