import { afterEach, describe, expect, it, vi } from "vitest";

import { setClipboardText } from "../test/tauri-clipboard";
import { readClipboard } from "./clipboard";

function useDesktopHost(present: boolean): void {
  if (!present) {
    delete (window as unknown as Record<string, unknown>)["__TAURI_INTERNALS__"];
    return;
  }
  Object.defineProperty(window, "__TAURI_INTERNALS__", {
    configurable: true,
    writable: true,
    value: {},
  });
}

function useBrowserClipboard(readText: () => Promise<string>): void {
  Object.defineProperty(navigator, "clipboard", {
    configurable: true,
    value: { readText },
  });
}

describe("readClipboard", () => {
  afterEach(() => {
    setClipboardText(null);
    useDesktopHost(false);
  });

  it("reads through the host, which is the only path that works in the packaged app", async () => {
    useDesktopHost(true);
    setClipboardText("systemctl status nginx");
    useBrowserClipboard(() => Promise.reject(new Error("read permission denied")));

    expect(await readClipboard()).toBe("systemctl status nginx");
  });

  it("falls back to the browser API outside the desktop host", async () => {
    useDesktopHost(false);
    useBrowserClipboard(() => Promise.resolve("from the browser"));

    expect(await readClipboard()).toBe("from the browser");
  });

  it("reports nothing to paste when neither path yields text", async () => {
    useDesktopHost(true);
    setClipboardText(null);
    useBrowserClipboard(() => Promise.reject(new Error("read permission denied")));

    expect(await readClipboard()).toBeNull();
  });

  it("keeps an empty host clipboard from falling through to the browser", async () => {
    useDesktopHost(true);
    setClipboardText("");
    const readText = vi.fn(() => Promise.resolve("stale"));
    useBrowserClipboard(readText);

    expect(await readClipboard()).toBe("");
    expect(readText).not.toHaveBeenCalled();
  });
});
