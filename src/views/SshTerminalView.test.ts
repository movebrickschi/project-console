import { flushPromises, mount } from "@vue/test-utils";
import { describe, expect, it } from "vitest";
import { createMemoryHistory, createRouter } from "vue-router";

import SshTerminalView from "./SshTerminalView.vue";

describe("SshTerminalView", () => {
  it("redirects to the hosts workspace", async () => {
    const router = createRouter({
      history: createMemoryHistory(),
      routes: [
        { path: "/ssh", name: "ssh", component: SshTerminalView },
        { path: "/hosts", name: "hosts", component: { template: "<div>hosts</div>" } },
      ],
    });
    await router.push({ name: "ssh" });
    await router.isReady();
    mount(SshTerminalView, { global: { plugins: [router] } });
    await flushPromises();
    expect(router.currentRoute.value.name).toBe("hosts");
  });
});
