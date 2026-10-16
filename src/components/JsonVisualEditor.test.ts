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

  it("keeps the old number when the field is cleared or invalid", async () => {
    const wrapper = mount(JsonVisualEditor, {
      props: { modelValue: '{"port":80}', syntax: "json" },
    });
    const port = wrapper.findAll("input").find((input) => {
      return (input.element as HTMLInputElement).value === "80";
    });
    await port?.setValue("");
    await port?.trigger("change");
    const emitted = wrapper.emitted("update:modelValue") ?? [];
    expect(emitted.every(([source]) => JSON.parse(source as string).port === 80)).toBe(true);
    expect((port?.element as HTMLInputElement).value).toBe("80");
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
