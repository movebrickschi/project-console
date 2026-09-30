import { mount } from "@vue/test-utils";
import { describe, expect, it } from "vitest";

import NginxVisualEditor from "./NginxVisualEditor.vue";

const SAMPLE = [
  "server {",
  "    listen 80;",
  "    server_name example.com;",
  "    location / {",
  "        root /usr/share/nginx/html;",
  "    }",
  "}",
  "",
].join("\n");

function emittedSource(wrapper: ReturnType<typeof mount>): string {
  const events = wrapper.emitted("update:modelValue");
  const last = events?.at(-1)?.[0];
  return typeof last === "string" ? last : "";
}

describe("NginxVisualEditor", () => {
  it("shows the block outline for a parsed server", () => {
    const wrapper = mount(NginxVisualEditor, { props: { modelValue: SAMPLE } });

    expect(wrapper.text()).toContain("根配置");
    expect(wrapper.text()).toContain("server example.com");
    expect(wrapper.text()).toContain("location /");
    const listen = wrapper.findAll("input").find((input) => {
      return (input.element as HTMLInputElement).value === "listen";
    });
    expect(listen).toBeDefined();
  });

  it("writes listen changes back as nginx source", async () => {
    const wrapper = mount(NginxVisualEditor, { props: { modelValue: SAMPLE } });
    const args = wrapper.findAll("input").find((input) => {
      return (input.element as HTMLInputElement).value === "80";
    });
    expect(args).toBeDefined();

    await args?.setValue("443 ssl");
    await args?.trigger("change");

    expect(emittedSource(wrapper)).toContain("listen 443 ssl;");
    expect(emittedSource(wrapper)).toContain("server_name example.com;");
  });

  it("inserts a reverse-proxy location from the block menu", async () => {
    const wrapper = mount(NginxVisualEditor, { props: { modelValue: SAMPLE } });
    await wrapper.get("button[aria-label='要添加的块']").trigger("click");
  const blockOption = wrapper
    .findAll('[role="option"]')
    .find((option) => option.attributes("data-value") === "proxy-location");
  await blockOption?.trigger("click");
    const add = wrapper.findAll("button").find((button) => button.text() === "添加块");
    await add?.trigger("click");

    const source = emittedSource(wrapper);
    expect(source).toContain("location /api {");
    expect(source).toContain("proxy_pass http://backend;");
    expect(wrapper.text()).toContain("location /api");
  });

  it("explains a parse error instead of showing the form", () => {
    const wrapper = mount(NginxVisualEditor, { props: { modelValue: "listen 80\n" } });

    expect(wrapper.text()).toContain("无法解析为 Nginx 配置");
    expect(wrapper.text()).toContain("缺少分号");
    expect(wrapper.find(".nginx-form").exists()).toBe(false);
  });
});
