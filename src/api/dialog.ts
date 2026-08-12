import { open } from "@tauri-apps/plugin-dialog";

import { isDesktopHost } from "./client";

/**
 * Opens the native directory picker.
 *
 * Returns `null` when the user cancels or when the page runs outside the
 * desktop host, so callers always fall back to manual entry.
 */
export async function pickDirectory(defaultPath?: string): Promise<string | null> {
  if (!isDesktopHost()) {
    return null;
  }
  const selected = await open({
    directory: true,
    multiple: false,
    ...(defaultPath === undefined || defaultPath === "" ? {} : { defaultPath }),
  });
  return typeof selected === "string" ? selected : null;
}

/**
 * Opens the native file picker for an executable.
 *
 * No extension filter is applied: what counts as runnable differs per platform,
 * and a filter that guesses wrong hides the very file the operator came for.
 */
export async function pickExecutable(defaultPath?: string): Promise<string | null> {
  if (!isDesktopHost()) {
    return null;
  }
  const selected = await open({
    directory: false,
    multiple: false,
    ...(defaultPath === undefined || defaultPath === "" ? {} : { defaultPath }),
  });
  return typeof selected === "string" ? selected : null;
}
