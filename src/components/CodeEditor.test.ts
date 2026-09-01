import { flushPromises, mount } from "@vue/test-utils";
import { describe, expect, it } from "vitest";

import CodeEditor from "./CodeEditor.vue";

describe("CodeEditor", () => {
  it("mounts a CodeMirror surface for nginx source", async () => {
    const wrapper = mount(CodeEditor, {
      props: { modelValue: "listen 80;\n", language: "nginx" },
      attachTo: document.body,
    });
    await flushPromises();

    expect(wrapper.find(".cm-editor").exists()).toBe(true);
    expect(wrapper.find(".cm-content").text()).toContain("listen 80;");
    wrapper.unmount();
  });
});
