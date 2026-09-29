import { defineComponent, nextTick } from "vue";
import { mount } from "@vue/test-utils";
import { createPinia, setActivePinia } from "pinia";
import { beforeEach, describe, expect, it } from "vitest";

import { useTerminalPaletteStore } from "../stores/terminalPalette";
import { NAMED_PALETTES } from "../utils/terminalPalette";
import {
  applyPaletteCss,
  installPaletteStylesheet,
  paintPaletteDom,
  paletteHostStyle,
  paletteStylesheet,
  PALETTE_STYLE_ID,
  terminalBackdropHostStyle,
  useXtermPalette,
} from "./xtermPalette";

function fakeTerminal() {
  const themes: Array<Record<string, string>> = [];
  const refreshes: Array<[number, number]> = [];
  const terminal = {
    rows: 24,
    options: {
      get theme() {
        return themes.at(-1) ?? {};
      },
      set theme(value: Record<string, string>) {
        themes.push(value);
      },
    },
    refresh(start: number, end: number) {
      refreshes.push([start, end]);
    },
  };
  return { terminal, themes, refreshes };
}

describe("useXtermPalette", () => {
  beforeEach(() => {
    setActivePinia(createPinia());
    document.documentElement.dataset["theme"] = "dark";
  });

  it("repaints xterm when the named scheme changes", async () => {
    const { terminal, themes, refreshes } = fakeTerminal();
    const Host = defineComponent({
      setup() {
        useXtermPalette({ scope: "remote", getTerminal: () => terminal as never });
        return {};
      },
      template: "<div />",
    });
    mount(Host);

    const palettes = useTerminalPaletteStore();
    palettes.applyScheme("remote", "dracula");
    await nextTick();

    expect(themes.at(-1)?.background).toBe(NAMED_PALETTES.dracula.background);
    expect(themes.at(-1)?.brightGreen).toBe(NAMED_PALETTES.dracula.brightGreen);
    expect(refreshes.at(-1)).toEqual([0, 23]);
  });

  it("repaints xterm when a custom colour is edited", async () => {
    const { terminal, themes } = fakeTerminal();
    const Host = defineComponent({
      setup() {
        useXtermPalette({ scope: "remote", getTerminal: () => terminal as never });
        return {};
      },
      template: "<div />",
    });
    mount(Host);

    const palettes = useTerminalPaletteStore();
    palettes.editAsCustom("remote", NAMED_PALETTES.tango);
    palettes.updateCustom("remote", "green", "#00FF00");
    await nextTick();

    expect(themes.at(-1)?.green).toBe("#00FF00");
    expect(themes.at(-1)?.red).toBe(NAMED_PALETTES.tango.red);
  });

  it("does not repaint an SSH terminal when the local scheme changes", async () => {
    const { terminal, themes } = fakeTerminal();
    const Host = defineComponent({
      setup() {
        useXtermPalette({ scope: "remote", getTerminal: () => terminal as never });
        return {};
      },
      template: "<div />",
    });
    mount(Host);
    const before = themes.length;

    const palettes = useTerminalPaletteStore();
    palettes.applyScheme("local", "powershell");
    await nextTick();

    expect(themes.length).toBe(before);
  });

  it("exposes CSS variables so the host can override xterm's black viewport", () => {
    const style = paletteHostStyle(NAMED_PALETTES.powershell, NAMED_PALETTES.powershell.background);
    expect(style["background-color"]).toBe("#012456");
    expect(style["--xt-bg"]).toBe("#012456");
    expect(style["--xt-fg"]).toBe("#CCCCCC");
    expect(style["--xt-green"]).toBe("#13A10E");
  });

  it("writes CSS variables onto the host so xterm descendants inherit them", () => {
    const host = document.createElement("div");
    applyPaletteCss(host, paletteHostStyle(NAMED_PALETTES.dracula, NAMED_PALETTES.dracula.background));
    expect(host.style.getPropertyValue("--xt-fg")).toBe("#F8F8F2");
    expect(host.style.getPropertyValue("--xt-bg")).toBe("#282A36");
    expect(host.style.backgroundColor.replaceAll(" ", "").toLowerCase()).toMatch(/#282a36|rgb\(40,42,54\)/);
  });


  it("applies backdrop image longhands without using the background shorthand", () => {
    const host = document.createElement("div");
    const style = terminalBackdropHostStyle(
      paletteHostStyle(NAMED_PALETTES.dracula, "#00000000"),
      {
        backgroundUrl: "data:image/png;base64,ee",
        opacity: 22,
        paletteBackground: NAMED_PALETTES.dracula.background,
      },
    );
    applyPaletteCss(host, style);
    expect(host.style.backgroundImage).toContain("data:image/png;base64,ee");
    expect(host.style.backgroundSize).toBe("cover");
    expect(host.style.backgroundPosition).toMatch(/^center(\s+center)?$/);
    expect(host.style.getPropertyValue("--terminal-bg-veil-color")).toBe(
      NAMED_PALETTES.dracula.background,
    );
    // Must not have cleared the image via shorthand.
    expect(host.style.backgroundImage).not.toBe("none");
  });

  it("preserves an existing background-image when applying a transparent palette", () => {
    const host = document.createElement("div");
    host.style.backgroundImage = 'url("data:image/png;base64,aa")';
    host.style.backgroundSize = "cover";
    applyPaletteCss(host, paletteHostStyle(NAMED_PALETTES.dracula, "#00000000"));
    expect(host.style.backgroundImage).toContain("data:image/png;base64,aa");
    expect(host.style.backgroundSize).toBe("cover");
    expect(host.style.backgroundColor.replaceAll(" ", "").toLowerCase()).toMatch(
      /#00000000|rgba\(0,\s*0,\s*0,\s*0\)/,
    );
  });

  it("does not assign the background shorthand that would clear a backdrop image", () => {
    const host = document.createElement("div");
    // Simulate a prior paint that used the shorthand (resets image to none).
    host.style.background = "#012456";
    host.style.backgroundImage = 'url("data:image/png;base64,bb")';
    applyPaletteCss(host, paletteHostStyle(NAMED_PALETTES.dracula, "#00000000"));
    expect(host.style.backgroundImage).toContain("data:image/png;base64,bb");
    expect(host.style.getPropertyValue("background-color").replaceAll(" ", "").toLowerCase()).toMatch(
      /#00000000|rgba\(0,\s*0,\s*0,\s*0\)/,
    );
  });

  it("installs a document stylesheet with concrete hex colours", () => {
    const css = paletteStylesheet(NAMED_PALETTES.powershell, NAMED_PALETTES.powershell.background);
    expect(css).toContain("background-color: #012456 !important");
    expect(css).toContain("color: #CCCCCC !important");
    expect(css).toContain(".xterm-fg-2 { color: #13A10E !important; }");

    installPaletteStylesheet(NAMED_PALETTES.dracula, NAMED_PALETTES.dracula.background);
    const el = document.getElementById(PALETTE_STYLE_ID);
    expect(el?.textContent).toContain("#282A36");
    expect(el?.textContent).toContain("#50FA7B");
  });

  it("forces colour onto xterm viewport nodes", () => {
    const host = document.createElement("div");
    host.className = "terminal-host";
    const viewport = document.createElement("div");
    viewport.className = "xterm-viewport";
    host.appendChild(viewport);
    paintPaletteDom(host, NAMED_PALETTES.powershell, NAMED_PALETTES.powershell.background);
    expect(viewport.style.getPropertyValue("background-color")).toBe("#012456");
    expect(viewport.style.getPropertyPriority("background-color")).toBe("important");
    expect(viewport.style.getPropertyValue("color")).toBe("#CCCCCC");
  });

  it("builds backdrop host style with image longhands and opaque veil colour", () => {
    const base = paletteHostStyle(NAMED_PALETTES.dracula, "#00000000");
    const style = terminalBackdropHostStyle(base, {
      backgroundUrl: "data:image/png;base64,cc",
      opacity: 40,
      paletteBackground: NAMED_PALETTES.dracula.background,
    });
    expect(style.backgroundImage).toContain("data:image/png;base64,cc");
    expect(style.backgroundSize).toBe("cover");
    expect(style.backgroundPosition).toBe("center");
    expect(style["background-color"]).toBe("#00000000");
    expect(style["--terminal-bg-image"]).toContain("data:image/png;base64,cc");
    expect(style["--terminal-bg-veil"]).toBe("0.6");
    expect(style["--terminal-bg-veil-color"]).toBe(NAMED_PALETTES.dracula.background);
  });

  it("clamps backdrop opacity into 0..100 for the veil", () => {
    const base = paletteHostStyle(NAMED_PALETTES.powershell, "#00000000");
    expect(
      terminalBackdropHostStyle(base, {
        backgroundUrl: "data:image/png;base64,dd",
        opacity: 150,
        paletteBackground: "#012456",
      })["--terminal-bg-veil"],
    ).toBe("0");
    expect(
      terminalBackdropHostStyle(base, {
        backgroundUrl: "data:image/png;base64,dd",
        opacity: -10,
        paletteBackground: "#012456",
      })["--terminal-bg-veil"],
    ).toBe("1");
  });
});
