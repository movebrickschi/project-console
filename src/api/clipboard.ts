import { readText } from "@tauri-apps/plugin-clipboard-manager";

import { isDesktopHost } from "./client";

/**
 * Reads clipboard text through the desktop host.
 *
 * WebView2 only grants the page `navigator.clipboard.readText` when the webview
 * is built with clipboard access enabled, which Tauri's window config cannot
 * ask for — so in the packaged app the page can never read the clipboard and
 * every paste fails. The host reads it natively instead.
 *
 * Returns `null` outside the desktop host and whenever the clipboard holds no
 * text, so callers can fall back or tell the operator there is nothing to paste.
 */
export async function readHostClipboardText(): Promise<string | null> {
  if (!isDesktopHost()) {
    return null;
  }
  try {
    return await readText();
  } catch {
    return null;
  }
}
