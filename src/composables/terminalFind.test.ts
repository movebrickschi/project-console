import { mount } from "@vue/test-utils";
import { describe, expect, it } from "vitest";
import { nextTick } from "vue";

import {
  terminalSearchDecorations,
  useTerminalFind,
  type TerminalSearchTarget,
} from "./terminalFind";

function mountFind(active = true) {
  const calls: Array<{ op: string; term: string; incremental?: boolean | undefined }> = [];
  let fireResults: ((event: { resultIndex: number; resultCount: number }) => void) | undefined;
  const addon: TerminalSearchTarget = {
    findNext(term, options) {
      calls.push({ op: "next", term, incremental: options?.incremental });
      fireResults?.({ resultIndex: 0, resultCount: 2 });
      return true;
    },
    findPrevious(term, options) {
      calls.push({ op: "prev", term, incremental: options?.incremental });
      fireResults?.({ resultIndex: 1, resultCount: 2 });
      return true;
    },
    clearDecorations() {
      calls.push({ op: "clear", term: "" });
    },
    onDidChangeResults(listener) {
      fireResults = listener;
      return {
        dispose() {
          fireResults = undefined;
        },
      };
    },
  };
  const host = document.createElement("div");
  document.body.appendChild(host);
  let api: ReturnType<typeof useTerminalFind> | undefined;
  const wrapper = mount({
    setup() {
      api = useTerminalFind({
        active: () => active,
        decorations: () => terminalSearchDecorations("dark"),
      });
      api.attach(addon, host);
      return api;
    },
    template: "<div />",
  });
  if (api === undefined) {
    throw new Error("expected find api");
  }
  return { api, calls, host, wrapper };
}

function key(
  name: string,
  modifiers: { ctrl?: boolean; shift?: boolean; type?: string } = {},
): KeyboardEvent {
  return new KeyboardEvent(modifiers.type ?? "keydown", {
    key: name,
    code: name.length === 1 ? `Key${name.toUpperCase()}` : "",
    ctrlKey: modifiers.ctrl === true,
    shiftKey: modifiers.shift === true,
    bubbles: true,
    cancelable: true,
  });
}

describe("useTerminalFind", () => {
  it("opens on Ctrl+F and does not let the chord reach the PTY", async () => {
    const { api, host, wrapper } = mountFind();
    const event = key("f", { ctrl: true });
    expect(api.handleKey(event)).toBe(false);
    expect(event.defaultPrevented).toBe(true);
    await nextTick();
    expect(api.open.value).toBe(true);

    const captured = key("f", { ctrl: true });
    host.dispatchEvent(captured);
    expect(captured.defaultPrevented).toBe(true);
    wrapper.unmount();
    host.remove();
  });

  it("highlights as the query changes and steps through hits", async () => {
    const { api, calls, wrapper, host } = mountFind();
    api.openFind();
    await nextTick();
    api.query.value = "error";
    await nextTick();
    expect(calls.some((call) => call.op === "next" && call.term === "error" && call.incremental)).toBe(
      true,
    );
    expect(api.matchLabel.value).toBe("1/2");

    api.nextMatch();
    api.prevMatch();
    expect(calls.filter((call) => call.op === "next" && call.incremental === false)).toHaveLength(1);
    expect(calls.filter((call) => call.op === "prev")).toHaveLength(1);

    const esc = key("Escape");
    expect(api.handleKey(esc)).toBe(false);
    // First Escape clears the query; the find bar stays open.
    expect(api.query.value).toBe("");
    expect(api.open.value).toBe(true);

    expect(api.handleKey(key("Escape"))).toBe(false);
    expect(api.open.value).toBe(false);
    expect(calls.at(-1)?.op).toBe("clear");
    wrapper.unmount();
    host.remove();
  });

  it("keeps decorations in #RRGGBB so xterm will accept them", () => {
    const dark = terminalSearchDecorations("dark");
    const light = terminalSearchDecorations("light");
    expect(dark.matchBackground).toMatch(/^#[0-9A-F]{6}$/);
    expect(light.activeMatchBackground).toMatch(/^#[0-9A-F]{6}$/);
  });
});
