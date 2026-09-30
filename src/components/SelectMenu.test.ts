import { mount } from "@vue/test-utils";
import { describe, expect, it } from "vitest";

import { selectOptionLabels, selectValue, setSelect } from "../test/select";
import SelectMenu from "./SelectMenu.vue";

describe("SelectMenu", () => {
  it("shows the selected label and updates through the trigger id", async () => {
    const wrapper = mount(SelectMenu, {
      props: {
        id: "demo",
        modelValue: "b",
        options: [
          { value: "a", label: "甲" },
          { value: "b", label: "乙" },
          { value: "c", label: "丙" },
        ],
        "onUpdate:modelValue": (value: string) => wrapper.setProps({ modelValue: value }),
      },
    });

    expect(selectValue(wrapper, "demo")).toBe("b");
    expect(wrapper.get("#demo").text()).toContain("乙");
    expect(await selectOptionLabels(wrapper, "demo")).toEqual(["甲", "乙", "丙"]);

    await setSelect(wrapper, "demo", "c");
    expect(wrapper.emitted("update:modelValue")?.at(-1)).toEqual(["c"]);
    expect(selectValue(wrapper, "demo")).toBe("c");
  });

  it("closes on Escape and moves with arrow keys", async () => {
    const wrapper = mount(SelectMenu, {
      props: {
        id: "keys",
        modelValue: "a",
        options: [
          { value: "a", label: "甲" },
          { value: "b", label: "乙" },
        ],
        "onUpdate:modelValue": (value: string) => wrapper.setProps({ modelValue: value }),
      },
      attachTo: document.body,
    });

    await wrapper.get("#keys").trigger("keydown", { key: "ArrowDown" });
    expect(wrapper.get("#keys").attributes("aria-expanded")).toBe("true");

    document.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowDown", bubbles: true }));
    document.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
    await wrapper.vm.$nextTick();

    expect(wrapper.emitted("update:modelValue")?.at(-1)).toEqual(["b"]);
    expect(wrapper.get("#keys").attributes("aria-expanded")).toBe("false");

    await wrapper.get("#keys").trigger("click");
    document.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
    await wrapper.vm.$nextTick();
    expect(wrapper.get("#keys").attributes("aria-expanded")).toBe("false");

    wrapper.unmount();
  });

  it("forwards aria-label onto the trigger for unlabeled fields", () => {
    const wrapper = mount(SelectMenu, {
      props: {
        modelValue: "x",
        options: [{ value: "x", label: "X" }],
      },
      attrs: { "aria-label": "要添加的块" },
    });
    expect(wrapper.get("button").attributes("aria-label")).toBe("要添加的块");
  });
});