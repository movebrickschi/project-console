import { flushPromises, mount } from "@vue/test-utils";
import { beforeEach, describe, expect, it } from "vitest";

import { installFakeHost, sampleSshSession } from "../test/harness";
import { useTerminalPaletteStore } from "../stores/terminalPalette";
import { NAMED_PALETTES } from "../utils/terminalPalette";
import TerminalCommandBar from "./TerminalCommandBar.vue";

function setup() {
  installFakeHost({
    "ssh.historyList": () => ({ items: [] }),
  });
}

describe("TerminalCommandBar palette", () => {
  beforeEach(() => {
    window.localStorage.clear();
  });

  it("paints command text with the SSH palette", async () => {
    setup();
    useTerminalPaletteStore().applyScheme("remote", "powershell");
    const wrapper = mount(TerminalCommandBar, {
      props: { session: sampleSshSession(), active: true },
    });
    await flushPromises();

    const style = wrapper.get(".bar").attributes("style") ?? "";
    expect(style).toContain(NAMED_PALETTES.powershell.background);
    expect(style).toContain(NAMED_PALETTES.powershell.foreground);
  });

  it("does not follow the local console palette", async () => {
    setup();
    const palettes = useTerminalPaletteStore();
    palettes.applyScheme("local", "powershell");
    palettes.applyScheme("remote", "dracula");
    const wrapper = mount(TerminalCommandBar, {
      props: { session: sampleSshSession(), active: true },
    });
    await flushPromises();

    const style = wrapper.get(".bar").attributes("style") ?? "";
    expect(style).toContain(NAMED_PALETTES.dracula.foreground);
    expect(style).not.toContain(NAMED_PALETTES.powershell.background);
  });
});
