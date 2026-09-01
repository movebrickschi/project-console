import { mount } from "@vue/test-utils";
import { describe, expect, it } from "vitest";

import IniVisualEditor from "./IniVisualEditor.vue";

function lastSource(wrapper: ReturnType<typeof mount>): string {
  const events = wrapper.emitted("update:modelValue");
  const last = events?.at(-1)?.[0];
  return typeof last === "string" ? last : "";
}

describe("IniVisualEditor", () => {
  it("edits an env value and writes KEY=value", async () => {
    const wrapper = mount(IniVisualEditor, {
      props: { modelValue: "PORT=80\nHOST=localhost\n", iniStyle: "env" },
    });
    const port = wrapper.findAll("input").find((input) => {
      return (input.element as HTMLInputElement).value === "80";
    });
    expect(port).toBeDefined();
    await port?.setValue("443");
    await port?.trigger("change");
    expect(lastSource(wrapper)).toContain("PORT=443");
    expect(lastSource(wrapper)).toContain("HOST=localhost");
  });

  it("edits an ini section pair", async () => {
    const wrapper = mount(IniVisualEditor, {
      props: { modelValue: "[database]\nhost = 127.0.0.1\n", iniStyle: "ini" },
    });
    expect(wrapper.find("input[aria-label='节名 database']").exists()).toBe(true);
    const host = wrapper.findAll("input").find((input) => {
      return (input.element as HTMLInputElement).value === "127.0.0.1";
    });
    await host?.setValue("10.0.0.1");
    await host?.trigger("change");
    expect(lastSource(wrapper)).toContain("host = 10.0.0.1");
  });

  it("explains a line without equals", () => {
    const wrapper = mount(IniVisualEditor, {
      props: { modelValue: "PORT 80\n", iniStyle: "env" },
    });
    expect(wrapper.text()).toContain("无法解析为配置文件");
  });
});
