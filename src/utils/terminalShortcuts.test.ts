import { flushPromises } from "@vue/test-utils";
import { describe, expect, it } from "vitest";

import {
  bindTerminalShortcuts,
  DEFAULT_TERMINAL_SHORTCUTS,
  isFindShortcut,
  parseTerminalShortcuts,
  shortcutActionForKey,
  shortcutActionForMouse,
  shortcutSummary,
  type TerminalShortcutSettings,
  type TerminalShortcutTarget,
} from "./terminalShortcuts";

function settings(overrides: Partial<TerminalShortcutSettings> = {}): TerminalShortcutSettings {
  return { ...DEFAULT_TERMINAL_SHORTCUTS, ...overrides };
}

function key(
  letter: "c" | "v",
  modifiers: { shift?: boolean; ctrl?: boolean; alt?: boolean; meta?: boolean } = {},
): {
  ctrlKey: boolean;
  metaKey: boolean;
  altKey: boolean;
  shiftKey: boolean;
  key: string;
  code: string;
} {
  return {
    ctrlKey: modifiers.ctrl !== false,
    metaKey: modifiers.meta === true,
    altKey: modifiers.alt === true,
    shiftKey: modifiers.shift === true,
    key: modifiers.shift === true ? letter.toUpperCase() : letter,
    code: letter === "c" ? "KeyC" : "KeyV",
  };
}

describe("parseTerminalShortcuts", () => {
  it("returns the PuTTY-style defaults for missing or garbage input", () => {
    expect(parseTerminalShortcuts(null)).toEqual(DEFAULT_TERMINAL_SHORTCUTS);
    expect(parseTerminalShortcuts("nope")).toEqual(DEFAULT_TERMINAL_SHORTCUTS);
    expect(parseTerminalShortcuts({ copyOnSelect: "yes" })).toEqual(DEFAULT_TERMINAL_SHORTCUTS);
  });

  it("keeps recognised booleans and ignores the rest", () => {
    expect(
      parseTerminalShortcuts({
        copyOnSelect: false,
        pasteOnRightClick: false,
        ctrlCInterrupt: true,
        extra: true,
      }),
    ).toEqual(
      settings({
        copyOnSelect: false,
        pasteOnRightClick: false,
      }),
    );
  });
});

describe("shortcutSummary", () => {
  it("describes the defaults in the order copy, paste, interrupt", () => {
    expect(shortcutSummary(DEFAULT_TERMINAL_SHORTCUTS)).toBe("选中即复制 · 右击粘贴 · Ctrl+C 中断");
  });
});

describe("shortcutActionForKey", () => {
  it("lets Ctrl+C through so xterm can send SIGINT", () => {
    expect(shortcutActionForKey(key("c"), settings(), false)).toBeNull();
    expect(shortcutActionForKey(key("c"), settings(), true)).toBeNull();
  });

  it("copies on Ctrl+C only when that binding is on and there is a selection", () => {
    const bound = settings({ copyOnCtrlC: true });
    expect(shortcutActionForKey(key("c"), bound, true)).toBe("copy");
    expect(shortcutActionForKey(key("c"), bound, false)).toBeNull();
  });

  it("swallows Ctrl+C when interrupt is off and nothing copies", () => {
    expect(shortcutActionForKey(key("c"), settings({ ctrlCInterrupt: false }), false)).toBe(
      "swallow",
    );
  });

  it("copies or pastes on the Ctrl+Shift chords when those bindings are on", () => {
    expect(shortcutActionForKey(key("c", { shift: true }), settings(), true)).toBeNull();
    expect(
      shortcutActionForKey(key("c", { shift: true }), settings({ copyOnCtrlShiftC: true }), true),
    ).toBe("copy");
    expect(
      shortcutActionForKey(key("v", { shift: true }), settings({ pasteOnCtrlShiftV: true }), false),
    ).toBe("paste");
    expect(shortcutActionForKey(key("v"), settings({ pasteOnCtrlV: true }), false)).toBe("paste");
  });

  it("takes Ctrl+F for local find instead of sending it to the PTY", () => {
    expect(
      shortcutActionForKey(
        { key: "f", code: "KeyF", ctrlKey: true, metaKey: false, altKey: false, shiftKey: false },
        settings(),
        false,
      ),
    ).toBe("find");
    expect(
      isFindShortcut({
        key: "f",
        code: "KeyF",
        ctrlKey: true,
        metaKey: false,
        altKey: false,
        shiftKey: false,
      }),
    ).toBe(true);
  });

  it("ignores Cmd and Alt so they cannot steal SIGINT or paste", () => {
    expect(shortcutActionForKey(key("c", { meta: true }), settings(), false)).toBeNull();
    expect(shortcutActionForKey(key("c", { alt: true }), settings(), false)).toBeNull();
    expect(
      shortcutActionForKey(key("v", { ctrl: true, alt: true }), settings({ pasteOnCtrlV: true }), false),
    ).toBeNull();
  });
});

describe("shortcutActionForMouse", () => {
  it("pastes on right-click by default and still blocks the browser menu if that is off", () => {
    expect(shortcutActionForMouse({ type: "contextmenu", button: 2 }, settings())).toBe("paste");
    expect(
      shortcutActionForMouse(
        { type: "contextmenu", button: 2 },
        settings({ pasteOnRightClick: false }),
      ),
    ).toBe("prevent-menu");
  });

  it("pastes on middle-click only when that binding is on", () => {
    expect(shortcutActionForMouse({ type: "mousedown", button: 1 }, settings())).toBeNull();
    expect(
      shortcutActionForMouse(
        { type: "mousedown", button: 1 },
        settings({ pasteOnMiddleClick: true }),
      ),
    ).toBe("paste");
  });
});

describe("bindTerminalShortcuts", () => {
  interface Harness {
    host: HTMLElement;
    selection: string;
    pasted: string[];
    written: string[];
    keyHandler: (event: KeyboardEvent) => boolean;
    fireSelection: () => void;
    dispose: () => void;
    setSelection: (text: string) => void;
  }

  function mount(
    current: TerminalShortcutSettings = settings(),
    extra: { beforeKey?: (event: KeyboardEvent) => boolean; onFind?: () => void } = {},
  ): Harness {
    const host = document.createElement("div");
    document.body.appendChild(host);
    let selection = "hello";
    let fireSelection = (): void => undefined;
    let keyHandler: (event: KeyboardEvent) => boolean = () => true;
    const pasted: string[] = [];
    const written: string[] = [];
    const terminal: TerminalShortcutTarget = {
      getSelection: () => selection,
      hasSelection: () => selection.length > 0,
      clearSelection: () => {
        selection = "";
      },
      paste: (data) => {
        pasted.push(data);
      },
      onSelectionChange: (listener) => {
        fireSelection = listener;
        return {
          dispose: () => {
            fireSelection = () => undefined;
          },
        };
      },
      attachCustomKeyEventHandler: (handler) => {
        keyHandler = handler;
      },
    };
    const dispose = bindTerminalShortcuts(terminal, host, {
      settings: () => current,
      writeClipboard: async (text) => {
        written.push(text);
        return true;
      },
      readClipboard: async () => "pasted",
      ...extra,
    });
    return {
      host,
      get selection() {
        return selection;
      },
      pasted,
      written,
      keyHandler,
      fireSelection: () => fireSelection(),
      dispose,
      setSelection: (text) => {
        selection = text;
      },
    };
  }

  it("copies the selection as soon as it changes when copy-on-select is on", () => {
    const harness = mount();
    harness.fireSelection();
    expect(harness.written).toEqual(["hello"]);
    harness.dispose();
    harness.host.remove();
  });

  it("does not copy on selection when that binding is off", () => {
    const harness = mount(settings({ copyOnSelect: false }));
    harness.fireSelection();
    expect(harness.written).toEqual([]);
    harness.dispose();
    harness.host.remove();
  });

  it("pastes on right-click and suppresses the browser menu", async () => {
    const harness = mount();
    const event = new MouseEvent("contextmenu", { bubbles: true, cancelable: true, button: 2 });
    harness.host.dispatchEvent(event);
    expect(event.defaultPrevented).toBe(true);
    await flushPromises();
    expect(harness.pasted).toEqual(["pasted"]);
    harness.dispose();
    harness.host.remove();
  });

  it("lets Ctrl+C reach xterm so the remote still gets SIGINT", () => {
    const harness = mount();
    const event = new KeyboardEvent("keydown", { key: "c", code: "KeyC", ctrlKey: true });
    expect(harness.keyHandler(event)).toBe(true);
    expect(event.defaultPrevented).toBe(false);
    harness.dispose();
    harness.host.remove();
  });

  it("copies on Ctrl+C and clears the selection so a second press can interrupt", () => {
    const current = settings({ copyOnCtrlC: true, copyOnSelect: false });
    const harness = mount(current);
    const event = new KeyboardEvent("keydown", {
      key: "c",
      code: "KeyC",
      ctrlKey: true,
      cancelable: true,
    });
    expect(harness.keyHandler(event)).toBe(false);
    expect(harness.written).toEqual(["hello"]);
    expect(harness.selection).toBe("");
    harness.dispose();
    harness.host.remove();
  });

  it("swallows Ctrl+F and opens find so the remote never sees \\x06", () => {
    const opened: string[] = [];
    const harness = mount(settings(), { onFind: () => opened.push("find") });
    const event = new KeyboardEvent("keydown", {
      key: "f",
      code: "KeyF",
      ctrlKey: true,
      cancelable: true,
    });
    expect(harness.keyHandler(event)).toBe(false);
    expect(event.defaultPrevented).toBe(true);
    expect(opened).toEqual(["find"]);
    harness.dispose();
    harness.host.remove();
  });

  it("lets beforeKey swallow a key before copy/paste bindings run", () => {
    const harness = mount(settings(), {
      beforeKey: (event) => event.key !== "Tab",
    });
    const tab = new KeyboardEvent("keydown", { key: "Tab", cancelable: true });
    expect(harness.keyHandler(tab)).toBe(false);
    const copy = new KeyboardEvent("keydown", { key: "c", code: "KeyC", ctrlKey: true });
    expect(harness.keyHandler(copy)).toBe(true);
    harness.dispose();
    harness.host.remove();
  });
});
