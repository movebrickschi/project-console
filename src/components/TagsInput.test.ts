import { mount } from "@vue/test-utils";
import { describe, expect, it } from "vitest";

import TagsInput from "./TagsInput.vue";

describe("TagsInput IME", () => {
  it("does not commit a tag on the Enter that confirms an IME candidate", async () => {
    const wrapper = mount(TagsInput, { props: { modelValue: [] } });
    const input = wrapper.get("input");
    await input.setValue("生产");
    await input.trigger("keydown", { key: "Enter", isComposing: true });
    expect(wrapper.emitted("update:modelValue")).toBeUndefined();
    await input.trigger("keydown", { key: "Enter" });
    expect(wrapper.emitted("update:modelValue")?.at(-1)).toEqual([["生产"]]);
  });
});
