import { flushPromises, mount } from "@vue/test-utils";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { nextTick } from "vue";
import { createMemoryHistory, createRouter, type Router } from "vue-router";

import App from "./App.vue";
import { SIDEBAR_DEFAULT_WIDTH, SIDEBAR_HOVER_DELAY, SIDEBAR_RAIL_WIDTH } from "./stores/sidebar";
import { installFakeHost, sampleSettings, sampleShellSession, sampleSshSession } from "./test/harness";

const blank = { template: "<div />" };

function testRouter(): Router {
  return createRouter({
    history: createMemoryHistory(),
    routes: [
      { path: "/projects", name: "projects", component: blank },
      { path: "/runs", name: "runs", component: blank },
      { path: "/hosts", name: "hosts", component: blank },
      { path: "/console", name: "console", component: blank },
      { path: "/ssh", name: "ssh", component: blank },
      { path: "/files", name: "files", component: blank },
      { path: "/settings", name: "settings", component: blank },
    ],
  });
}

/** Attached to the document so focus lands somewhere the drawer can see it. */
async function mountShell() {
  installFakeHost({
    "events.subscribe": () => ({ subscriptionId: "subscription-1" }),
    "settings.get": () => ({ settings: sampleSettings() }),
    "ssh.list": () => ({ items: [] }),
    "shell.list": () => ({ items: [] }),
    "sftp.sessions": () => ({ items: [] }),
    "hosts.list": () => ({ items: [] }),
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
      "主机",
      "本地",
      "终端",
      "设置",
    ]);

    // The rail lives in the flex row and pushes `.main`; it must not sit over it.
    expect(getComputedStyle(drawer.element).position).not.toBe("absolute");
    expect(getComputedStyle(wrapper.get(".main").element).marginLeft).not.toBe(
      `${SIDEBAR_RAIL_WIDTH}px`,
    );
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

  it("shows the destination view after clicking a sidebar route", async () => {
    const router = createRouter({
      history: createMemoryHistory(),
      routes: [
        { path: "/projects", name: "projects", component: { template: "<div>项目正文</div>" } },
        { path: "/runs", name: "runs", component: { template: "<div>运行正文</div>" } },
        { path: "/hosts", name: "hosts", component: { template: "<div>主机正文</div>" } },
        { path: "/console", name: "console", component: { template: "<div>本地正文</div>" } },
        { path: "/ssh", name: "ssh", component: { template: "<div>终端正文</div>" } },
        { path: "/settings", name: "settings", component: { template: "<div>设置正文</div>" } },
      ],
    });
    installFakeHost({
      "events.subscribe": () => ({ subscriptionId: "subscription-1" }),
      "settings.get": () => ({ settings: sampleSettings() }),
      "ssh.list": () => ({ items: [] }),
      "shell.list": () => ({ items: [] }),
      "sftp.sessions": () => ({ items: [] }),
      "hosts.list": () => ({ items: [] }),
    });
    await router.push({ name: "projects" });
    await router.isReady();
    const wrapper = mount(App, { attachTo: document.body, global: { plugins: [router] } });
    await flushPromises();

    const pages = [
      ["runs", "运行正文"],
      ["hosts", "主机正文"],
      ["console", "本地正文"],
      ["ssh", "终端正文"],
      ["settings", "设置正文"],
      ["projects", "项目正文"],
    ] as const;

    for (const [name, text] of pages) {
      await router.push({ name });
      await flushPromises();
      await nextTick();
      expect(wrapper.text()).toContain(text);
    }
  });

  it("keeps a workspace tab strip above every view", async () => {
    const wrapper = await mountShell();
    expect(wrapper.get('[aria-label="工作区标签"]').element).toBeTruthy();
    expect(wrapper.find('[aria-label="新建会话"]').exists()).toBe(false);
  });

  it("shows open SSH sessions in the workspace tab strip", async () => {
    installFakeHost({
      "events.subscribe": () => ({ subscriptionId: "subscription-1" }),
      "settings.get": () => ({ settings: sampleSettings() }),
      "ssh.list": () => ({ items: [sampleSshSession({ hostName: "web-prod" })] }),
      "shell.list": () => ({ items: [] }),
      "sftp.sessions": () => ({ items: [] }),
      "hosts.list": () => ({ items: [] }),
    });
    const router = testRouter();
    await router.push({ name: "projects" });
    await router.isReady();
    const wrapper = mount(App, { attachTo: document.body, global: { plugins: [router] } });
    await flushPromises();

    expect(wrapper.get(".workspace-tab-name").text()).toBe("web-prod");
  });

  it("keeps local consoles off the SSH workspace strip", async () => {
    installFakeHost({
      "events.subscribe": () => ({ subscriptionId: "subscription-1" }),
      "settings.get": () => ({ settings: sampleSettings() }),
      "ssh.list": () => ({ items: [sampleSshSession({ hostName: "web-prod" })] }),
      "shell.list": () => ({ items: [sampleShellSession()] }),
      "sftp.sessions": () => ({ items: [] }),
      "hosts.list": () => ({ items: [] }),
    });
    const router = testRouter();
    await router.push({ name: "ssh" });
    await router.isReady();
    const wrapper = mount(App, { attachTo: document.body, global: { plugins: [router] } });
    await flushPromises();

    const names = wrapper.findAll(".workspace-tab-name").map((node) => node.text());
    expect(names).toEqual(["web-prod"]);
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

  it("uses the app icon as the sidebar brand mark", async () => {
    const wrapper = await mountShell();
    const mark = wrapper.get(".brand-mark");
    const src = mark.attributes("src") ?? "";
    expect(mark.element.tagName).toBe("IMG");
    expect(src.startsWith("data:image/svg+xml")).toBe(true);
    expect(src).toContain("ff8a70");
    expect(wrapper.get(".brand").attributes("data-tauri-drag-region")).toBe("deep");
    expect(getComputedStyle(wrapper.get(".brand").element).boxShadow).toMatch(/^(none)?$/);
  });
});
