import { mount } from "@vue/test-utils";
import { describe, expect, it } from "vitest";

import JsonVisualEditor from "./JsonVisualEditor.vue";

function lastSource(wrapper: ReturnType<typeof mount>): string {
  const events = wrapper.emitted("update:modelValue");
  const last = events?.at(-1)?.[0];
  return typeof last === "string" ? last : "";
}

describe("JsonVisualEditor", () => {
  it("edits a json number field", async () => {
    const wrapper = mount(JsonVisualEditor, {
      props: { modelValue: '{"port":80}', syntax: "json" },
    });
    const port = wrapper.findAll("input").find((input) => {
      return (input.element as HTMLInputElement).value === "80";
    });
    expect(port).toBeDefined();
    await port?.setValue("443");
    await port?.trigger("change");
    expect(JSON.parse(lastSource(wrapper))).toEqual({ port: 443 });
  });

  it("edits a yaml mapping", async () => {
    const wrapper = mount(JsonVisualEditor, {
      props: { modelValue: "port: 80\n", syntax: "yaml" },
    });
    const port = wrapper.findAll("input").find((input) => {
      return (input.element as HTMLInputElement).value === "80";
    });
    await port?.setValue("443");
    await port?.trigger("change");
    expect(lastSource(wrapper)).toContain("port: 443");
  });

  it("explains invalid json", () => {
    const wrapper = mount(JsonVisualEditor, {
      props: { modelValue: "{", syntax: "json" },
    });
    expect(wrapper.text()).toContain("无法解析为 JSON");
  });
});
