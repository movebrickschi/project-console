import { mount } from "@vue/test-utils";
import { describe, expect, it } from "vitest";
import { defineComponent, h, nextTick, ref } from "vue";

import { useDialogFocus } from "./dialogFocus";

const Dialog = defineComponent({
  props: { open: { type: Boolean, required: true } },
  setup(props) {
    const root = ref<HTMLElement | null>(null);
    useDialogFocus({ isOpen: () => props.open, root });
    return () =>
      props.open
        ? h("div", { ref: root, role: "dialog", "aria-modal": "true" }, [
            h("button", { id: "first" }, "first"),
            h("button", { id: "last" }, "last"),
          ])
        : null;
  },
});

function press(key: string, shiftKey = false): KeyboardEvent {
  const event = new KeyboardEvent("keydown", { key, shiftKey, bubbles: true, cancelable: true });
  (document.activeElement ?? document.body).dispatchEvent(event);
  return event;
}

describe("useDialogFocus", () => {
  it("moves focus in, keeps Tab inside, and returns focus to the opener", async () => {
    const opener = document.createElement("button");
    document.body.append(opener);
    opener.focus();

    const wrapper = mount(Dialog, { props: { open: false }, attachTo: document.body });
    await wrapper.setProps({ open: true });
    await nextTick();
    expect(document.activeElement?.id).toBe("first");

    (document.getElementById("last") as HTMLElement).focus();
    const forward = press("Tab");
    expect(forward.defaultPrevented).toBe(true);
    expect(document.activeElement?.id).toBe("first");
    const backward = press("Tab", true);
    expect(backward.defaultPrevented).toBe(true);
    expect(document.activeElement?.id).toBe("last");

    await wrapper.setProps({ open: false });
    await nextTick();
    await nextTick();
    expect(document.activeElement).toBe(opener);

    wrapper.unmount();
    opener.remove();
  });
});