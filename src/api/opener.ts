import { openUrl } from "@tauri-apps/plugin-opener";

import { isDesktopHost } from "./client";

/**
 * Hands an address to the system browser.
 *
 * The capability only grants `http`/`https`, and this guard keeps a malformed
 * or unexpected scheme from ever reaching the host. Outside the desktop host
 * there is nothing to open, so the call is a no-op.
 */
export async function openExternalUrl(url: string): Promise<void> {
  if (!isDesktopHost()) {
    return;
  }
  let parsed: URL;
  try {
    parsed = new URL(url);
  } catch {
    throw new Error(`无法打开地址：${url}`);
  }
  if (parsed.protocol !== "http:" && parsed.protocol !== "https:") {
    throw new Error(`只支持打开 http/https 地址：${url}`);
  }
  await openUrl(url);
}
