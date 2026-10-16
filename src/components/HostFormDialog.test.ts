import { flushPromises, mount } from "@vue/test-utils";
import { describe, expect, it } from "vitest";

import { installFakeHost } from "../test/harness";
import HostFormDialog from "./HostFormDialog.vue";

describe("HostFormDialog Escape", () => {
  it("closes an open SelectMenu first and the dialog on the next Esc", async () => {
    installFakeHost({ "events.subscribe": () => ({ subscriptionId: "sub-1" }) });
    const wrapper = mount(HostFormDialog, {
      props: { open: true, host: null },
      attachTo: document.body,
    });
    await flushPromises();
    const trigger = wrapper.get('[aria-haspopup="listbox"]');
    await trigger.trigger("click");
    await flushPromises();
    expect(trigger.attributes("aria-expanded")).toBe("true");

    document.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
    await flushPromises();
    expect(trigger.attributes("aria-expanded")).toBe("false");
    expect(wrapper.emitted("close")).toBeUndefined();

    document.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
    await flushPromises();
    expect(wrapper.emitted("close")).toHaveLength(1);
    wrapper.unmount();
  });
});