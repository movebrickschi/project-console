import { mount } from "@vue/test-utils";
import { createPinia, setActivePinia } from "pinia";
import { beforeEach, describe, expect, it } from "vitest";

import type { CompleteItem } from "../utils/commandComplete";
import TerminalCompletePopup from "./TerminalCompletePopup.vue";

const items: CompleteItem[] = [
  {
    id: "history:1",
    kind: "history",
    label: "tail -f app.log",
    insert: "tail -f app.log",
    description: "来自历史 · 用过 3 次",
  },
  {
    id: "flag:tail:-f",
    kind: "flag",
    label: "-f",
    insert: "tail -f",
    description: "跟随文件增长持续输出",
  },
];

function mountPopup(overrides: Record<string, unknown> = {}) {
  return mount(TerminalCompletePopup, {
    props: {
      items,
      selected: 0,
      cursor: { x: 24, y: 40, cellHeight: 16 },
      hostSize: { width: 800, height: 400 },
      settingsOpen: false,
      ...overrides,
    },
  });
}

describe("TerminalCompletePopup", () => {
  beforeEach(() => {
    window.localStorage.clear();
    setActivePinia(createPinia());
  });

  it("lists suggestions and shows the selected description", () => {
    const wrapper = mountPopup();
    expect(wrapper.text()).toContain("tail -f app.log");
    expect(wrapper.text()).toContain("-f");
    expect(wrapper.text()).toContain("来自历史 · 用过 3 次");
    expect(wrapper.text()).toContain("↑/↓ 选择 · Tab 接受 · Esc 关闭");
    expect(wrapper.get("[aria-selected='true']").text()).toContain("tail -f app.log");
  });

  it("falls back to 暂无说明 when the selected item has no description", () => {
    const wrapper = mountPopup({
      items: [{ ...items[0], description: "" }],
    });
    expect(wrapper.text()).toContain("暂无说明");
  });

  it("emits accept when a row is clicked", async () => {
    const wrapper = mountPopup();
    await wrapper.get("[role='option']").trigger("click");
    expect(wrapper.emitted("accept")?.[0]).toEqual([items[0]]);
  });

  it("opens the settings sheet from the gear", async () => {
    const wrapper = mountPopup({ settingsOpen: true });
    expect(wrapper.text()).toContain("输入时显示补全");
    expect(wrapper.text()).toContain("历史命令");
    expect(wrapper.get('[aria-label="补全设置"]').attributes("aria-expanded")).toBe("true");
  });
});
