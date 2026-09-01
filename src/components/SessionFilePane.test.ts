import { flushPromises, mount } from "@vue/test-utils";
import { afterEach, beforeEach, describe, expect, it } from "vitest";

import {
  FILE_PANE_DEFAULT_WIDTH,
  FILE_PANE_MAX_WIDTH,
  FILE_PANE_MIN_WIDTH,
  resetSessionFilePaneLayout,
} from "../composables/sessionFilePane";
import { installFakeHost, sampleSftpSession, type FakeHost } from "../test/harness";
import { useSftpStore } from "../stores/sftp";
import { useWorkspaceTabsStore } from "../stores/workspaceTabs";
import SessionFilePane from "./SessionFilePane.vue";

function setup(items = [sampleSftpSession()]): FakeHost {
  return installFakeHost({
    "events.subscribe": () => ({ subscriptionId: "sub-1" }),
    "sftp.sessions": () => ({ items }),
    "sftp.open": () => ({ session: sampleSftpSession() }),
    "sftp.list": () => ({ path: "/root", entries: [] }),
  });
}

async function mountPane() {
  setup();
  const wrapper = mount(SessionFilePane, {
    props: { hostId: "host-1", hostName: "示例服务器", active: true },
    attachTo: document.body,
  });
  await flushPromises();
  return wrapper;
}

describe("SessionFilePane resize", () => {
  beforeEach(() => {
    window.localStorage.clear();
    window.localStorage.setItem("pc.files.collapsed", "0");
    resetSessionFilePaneLayout();
  });

  afterEach(() => {
    document.body.innerHTML = "";
  });

  it("starts at the default width with a drag handle", async () => {
    const wrapper = await mountPane();
    const pane = wrapper.get("aside");
    const handle = wrapper.get('[role="separator"]');

    expect(pane.attributes("style")).toContain(`width: ${FILE_PANE_DEFAULT_WIDTH}px`);
    expect(handle.attributes("aria-valuenow")).toBe(String(FILE_PANE_DEFAULT_WIDTH));
    expect(handle.attributes("aria-valuemin")).toBe(String(FILE_PANE_MIN_WIDTH));
    expect(handle.attributes("aria-valuemax")).toBe(String(FILE_PANE_MAX_WIDTH));
  });

  it("follows the pointer along the right edge and remembers the width", async () => {
    const wrapper = await mountPane();
    const handle = wrapper.get('[role="separator"]');
    const pane = wrapper.get("aside");

    await handle.trigger("pointerdown", { button: 0, clientX: FILE_PANE_DEFAULT_WIDTH, pointerId: 1 });
    await handle.trigger("pointermove", { clientX: 360, pointerId: 1 });
    expect(pane.attributes("style")).toContain("width: 360px");
    expect(handle.attributes("aria-valuenow")).toBe("360");

    await handle.trigger("pointerup", { clientX: 360, pointerId: 1 });
    expect(window.localStorage.getItem("pc.files.width")).toBe("360");
  });

  it("clamps a drag past the maximum", async () => {
    const wrapper = await mountPane();
    const handle = wrapper.get('[role="separator"]');

    await handle.trigger("pointerdown", { button: 0, clientX: 248, pointerId: 1 });
    await handle.trigger("pointermove", { clientX: 900, pointerId: 1 });
    expect(handle.attributes("aria-valuenow")).toBe(String(FILE_PANE_MAX_WIDTH));
  });

  it("hides the handle while collapsed and restores the remembered width", async () => {
    const wrapper = await mountPane();
    const handle = wrapper.get('[role="separator"]');

    await handle.trigger("pointerdown", { button: 0, clientX: 248, pointerId: 1 });
    await handle.trigger("pointermove", { clientX: 320, pointerId: 1 });
    await handle.trigger("pointerup", { clientX: 320, pointerId: 1 });

    await wrapper.get(".collapse").trigger("click");
    expect(wrapper.find('[role="separator"]').exists()).toBe(false);
    expect(wrapper.get("aside").attributes("style")).toContain("width: 32px");

    await wrapper.get(".collapse").trigger("click");
    expect(wrapper.get("aside").attributes("style")).toContain("width: 320px");
    expect(wrapper.find('[role="separator"]').exists()).toBe(true);
  });

  it("resets to the default width on a double-click", async () => {
    const wrapper = await mountPane();
    const handle = wrapper.get('[role="separator"]');

    await handle.trigger("pointerdown", { button: 0, clientX: 248, pointerId: 1 });
    await handle.trigger("pointermove", { clientX: 400, pointerId: 1 });
    await handle.trigger("pointerup", { clientX: 400, pointerId: 1 });
    await handle.trigger("dblclick");

    expect(wrapper.get("aside").attributes("style")).toContain(`width: ${FILE_PANE_DEFAULT_WIDTH}px`);
    expect(window.localStorage.getItem("pc.files.width")).toBe(String(FILE_PANE_DEFAULT_WIDTH));
  });
});

describe("SessionFilePane session", () => {
  beforeEach(() => {
    window.localStorage.clear();
    resetSessionFilePaneLayout();
  });

  afterEach(() => {
    document.body.innerHTML = "";
  });

  it("starts collapsed and does not open SFTP until expanded", async () => {
    const host = setup([]);
    const wrapper = mount(SessionFilePane, {
      props: { hostId: "host-1", hostName: "示例服务器", active: true },
      attachTo: document.body,
    });
    await flushPromises();

    expect(wrapper.find('[role="separator"]').exists()).toBe(false);
    expect(host.calls.filter((call) => call.method === "sftp.open")).toHaveLength(0);

    await wrapper.get(".collapse").trigger("click");
    await flushPromises();

    expect(host.calls.filter((call) => call.method === "sftp.open")).toEqual([
      { method: "sftp.open", params: { hostId: "host-1" } },
    ]);
    expect(useSftpStore().tabSessions).toHaveLength(0);
    expect(useWorkspaceTabsStore().selectedKey).toBeNull();
  });
});
