import { flushPromises, mount } from "@vue/test-utils";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { nextTick } from "vue";
import { createMemoryHistory, createRouter, type Router } from "vue-router";

import App from "./App.vue";
import { SIDEBAR_DEFAULT_WIDTH, SIDEBAR_HOVER_DELAY, SIDEBAR_RAIL_WIDTH } from "./stores/sidebar";
import { installFakeHost, sampleSettings } from "./test/harness";

const blank = { template: "<div />" };

function testRouter(): Router {
  return createRouter({
    history: createMemoryHistory(),
    routes: [
      { path: "/projects", name: "projects", component: blank },
      { path: "/runs", name: "runs", component: blank },
      { path: "/settings", name: "settings", component: blank },
    ],
  });
}

/** Attached to the document so focus lands somewhere the drawer can see it. */
async function mountShell() {
  installFakeHost({
    "events.subscribe": () => ({ subscriptionId: "subscription-1" }),
    "settings.get": () => ({ settings: sampleSettings() }),
  });
  const router = testRouter();
  await router.push({ name: "projects" });
  await router.isReady();
  const wrapper = mount(App, { attachTo: document.body, global: { plugins: [router] } });
  await flushPromises();
  return wrapper;
}

describe("App shell", () => {
  beforeEach(() => {
    window.localStorage.clear();
    document.body.innerHTML = "";
  });

  afterEach(() => {
    vi.useRealTimers();
  });

  it("opens under a pointer that stays and closes when it leaves", async () => {
    const wrapper = await mountShell();
    const drawer = wrapper.get("aside");
    expect(drawer.attributes("style")).toContain(`width: ${SIDEBAR_RAIL_WIDTH}px`);

    // Faked only now: mounting itself waits on timers.
    vi.useFakeTimers();
    await drawer.trigger("mouseenter");
    vi.advanceTimersByTime(SIDEBAR_HOVER_DELAY);
    await nextTick();

    expect(drawer.classes()).not.toContain("sidebar--rail");
    expect(drawer.attributes("style")).toContain(`width: ${SIDEBAR_DEFAULT_WIDTH}px`);

    await drawer.trigger("mouseleave");
    expect(drawer.classes()).toContain("sidebar--rail");

    // The rail is a visual state. The names are clipped away by the closing
    // edge rather than removed, so they still reach a screen reader.
    expect(wrapper.findAll(".nav-label").map((node) => node.text())).toEqual([
      "项目",
      "运行",
      "设置",
    ]);
  });

  it("opens for a keyboard, which has no pointer to hold it open with", async () => {
    const wrapper = await mountShell();
    const drawer = wrapper.get("aside");
    const link = wrapper.get<HTMLAnchorElement>(".nav-link");

    link.element.focus();
    await link.trigger("focusin");
    expect(drawer.classes()).not.toContain("sidebar--rail");

    await link.trigger("focusout", { relatedTarget: null });
    expect(drawer.classes()).toContain("sidebar--rail");
  });

  it("follows the pointer while the edge is dragged", async () => {
    const wrapper = await mountShell();
    const handle = wrapper.get('[role="separator"]');
    const drawer = wrapper.get("aside");

    // A drag holds the drawer open even once it has pulled the pointer out.
    await handle.trigger("pointerdown", { button: 0, clientX: 60 });
    await handle.trigger("pointermove", { clientX: 320 });
    expect(drawer.classes()).not.toContain("sidebar--rail");
    expect(drawer.attributes("style")).toContain("width: 320px");

    // Dragging back past the minimum is a request for narrow, not for the rail:
    // putting the drawer away is the pointer leaving, and nothing else.
    await handle.trigger("pointermove", { clientX: 100 });
    expect(drawer.classes()).not.toContain("sidebar--rail");
    expect(handle.attributes("aria-valuenow")).toBe("176");

    await handle.trigger("pointerup", { clientX: 100 });
    expect(drawer.classes()).toContain("sidebar--rail");
    expect(window.localStorage.getItem("console.sidebar.width")).toBe("176");
  });

  it("ignores moves that belong to no drag", async () => {
    const wrapper = await mountShell();

    await wrapper.get('[role="separator"]').trigger("pointermove", { clientX: 400 });
    expect(wrapper.get("aside").attributes("style")).toContain(`width: ${SIDEBAR_RAIL_WIDTH}px`);
  });

  it("moves the edge from the keyboard for anyone who cannot drag it", async () => {
    const wrapper = await mountShell();
    const handle = wrapper.get<HTMLElement>('[role="separator"]');

    // Reaching the handle opens the drawer, so the edge being moved is visible.
    handle.element.focus();
    await handle.trigger("focusin");
    await handle.trigger("keydown", { key: "ArrowRight" });
    expect(wrapper.get("aside").attributes("style")).toContain("width: 248px");
    expect(handle.attributes("aria-valuenow")).toBe("248");

    await handle.trigger("keydown", { key: "Home" });
    expect(wrapper.get("aside").attributes("style")).toContain("width: 176px");
  });
});
