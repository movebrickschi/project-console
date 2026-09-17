import { open } from "@tauri-apps/plugin-dialog";

import { isDesktopHost } from "./client";

function asPathList(selected: string | string[] | null): string[] | null {
  if (selected === null) {
    return null;
  }
  const paths = (Array.isArray(selected) ? selected : [selected]).filter((path) => path !== "");
  return paths.length === 0 ? null : paths;
}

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

/**
 * Opens the native multi-file picker used when the peer ran `rz`.
 *
 * Returns `null` when the user cancels or the page is not in the desktop host.
 */
export async function pickFiles(title?: string): Promise<string[] | null> {
  if (!isDesktopHost()) {
    return null;
  }
  const selected = await open({
    directory: false,
    multiple: true,
    title: title ?? "选择要发送的文件",
  });
  return asPathList(selected);
}

/**
 * Opens a directory picker for incoming `sz` transfers.
 *
 * All offered files are written under the chosen folder using their
 * sanitized remote names.
 */
export async function pickSaveDirectory(defaultPath?: string): Promise<string | null> {
  if (!isDesktopHost()) {
    return null;
  }
  const selected = await open({
    directory: true,
    multiple: false,
    title: "选择保存位置",
    ...(defaultPath === undefined || defaultPath === "" ? {} : { defaultPath }),
  });
  return typeof selected === "string" ? selected : null;
}
