import { mount, type VueWrapper } from "@vue/test-utils";
import { createPinia, getActivePinia, setActivePinia } from "pinia";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { nextTick } from "vue";

import { useTerminalPaletteStore } from "../stores/terminalPalette";
import { NAMED_PALETTES } from "../utils/terminalPalette";
import HostLogPane from "./HostLogPane.vue";

const LOG_TEXT = "error one\ninfo line\nerror two\n";

function press(
  key: string,
  modifiers: { ctrl?: boolean; meta?: boolean; shift?: boolean; alt?: boolean } = {},
): void {
  window.dispatchEvent(
    new KeyboardEvent("keydown", {
      key,
      ctrlKey: modifiers.ctrl === true,
      metaKey: modifiers.meta === true,
      shiftKey: modifiers.shift === true,
      altKey: modifiers.alt === true,
      bubbles: true,
      cancelable: true,
    }),
  );
}

async function mountPane(text = LOG_TEXT, follow = true) {
  const wrapper = mount(HostLogPane, {
    attachTo: document.body,
    global: { plugins: [getActivePinia() ?? createPinia()] },
    props: {
      title: "/var/log/nginx/error.log",
      text,
      loading: false,
      error: null,
      follow,
    },
  });
  await nextTick();
  return wrapper;
}

describe("HostLogPane", () => {
  let wrapper: VueWrapper | null = null;

  beforeEach(() => {
    setActivePinia(createPinia());
    Element.prototype.scrollIntoView = vi.fn();
  });

  afterEach(() => {
    wrapper?.unmount();
    wrapper = null;
  });

  it("opens find on Ctrl+F and highlights every hit", async () => {
    wrapper = await mountPane();
    press("f", { ctrl: true });
    await nextTick();

    const input = wrapper.get("#host-log-find");
    await input.setValue("error");
    await nextTick();

    const marks = wrapper.findAll("mark");
    expect(marks).toHaveLength(2);
    expect(marks.every((mark) => mark.text() === "error")).toBe(true);
    expect(marks[0]?.classes()).toContain("is-current");
    expect(marks[1]?.classes()).not.toContain("is-current");
    expect(wrapper.get(".find-count").text()).toBe("1/2");
  });

  it("cycles the current hit with next, previous, and Enter", async () => {
    wrapper = await mountPane();
    press("f", { ctrl: true });
    await nextTick();
    await wrapper.get("#host-log-find").setValue("error");
    await nextTick();

    await wrapper.get('[aria-label="下一个匹配"]').trigger("click");
    await nextTick();
    expect(wrapper.findAll("mark")[1]?.classes()).toContain("is-current");
    expect(wrapper.get(".find-count").text()).toBe("2/2");
    expect(wrapper.emitted("update:follow")?.at(-1)).toEqual([false]);

    await wrapper.get("#host-log-find").trigger("keydown", { key: "Enter", shiftKey: true });
    await nextTick();
    expect(wrapper.findAll("mark")[0]?.classes()).toContain("is-current");
    expect(wrapper.get(".find-count").text()).toBe("1/2");
  });

  it("clears find query on first Escape then closes on the second", async () => {
    wrapper = await mountPane();
    press("f", { meta: true });
    await nextTick();
    await wrapper.get("#host-log-find").setValue("error");
    await nextTick();
    expect(wrapper.findAll("mark")).toHaveLength(2);

    press("Escape");
    await nextTick();
    expect(wrapper.find("#host-log-find").exists()).toBe(true);
    expect((wrapper.get("#host-log-find").element as HTMLInputElement).value).toBe("");
    expect(wrapper.findAll("mark")).toHaveLength(0);

    press("Escape");
    await nextTick();
    expect(wrapper.find("#host-log-find").exists()).toBe(false);
    expect(wrapper.get(".log-body").text()).toBe(LOG_TEXT.replace(/\n$/, ""));
  });

  it("does not treat the empty-state copy as searchable text", async () => {
    wrapper = await mountPane("");
    await wrapper.get("button[title='Ctrl+F']").trigger("click");
    await nextTick();
    await wrapper.get("#host-log-find").setValue("日志");
    await nextTick();

    expect(wrapper.findAll("mark")).toHaveLength(0);
    expect(wrapper.get(".find-count").text()).toBe("无匹配");
    expect(wrapper.get(".log-body").text()).toBe("暂无日志");
  });

  it("paints a Java log line with the SSH scheme colours", async () => {
    const pinia = getActivePinia() ?? createPinia();
    setActivePinia(pinia);
    useTerminalPaletteStore().applyScheme("remote", "dracula");
    const line =
      "2026-09-04 14:47:51.034 [http-nio-8023-exec-7] INFO  com.hellome.Foo - GET /health";
    wrapper = await mountPane(line);

    const info = wrapper.findAll("span").find((node) => node.text() === "INFO");
    expect(info?.attributes("style")).toContain(NAMED_PALETTES.dracula.brightGreen);
    expect(wrapper.get(".log-body").text()).toContain("GET /health");
  });
});
