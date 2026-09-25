import { invoke } from "@tauri-apps/api/core";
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

/**
 * Opens the native multi-file picker used when the peer ran `rz`.
 *
 * Returns `null` when the user cancels or the page is not in the desktop host.
 */
export async function pickFiles(title?: string): Promise<string[] | null> {
  return pickLocalFiles(title ?? "选择要发送的文件");
}

/**
 * Opens a directory picker for incoming `sz` transfers.
 *
 * All offered files are written under the chosen folder using their
 * sanitized remote names.
 */
export async function pickSaveDirectory(defaultPath?: string): Promise<string | null> {
  return pickLocalDirectory("选择保存位置", defaultPath);
}

export interface LocalProgramRef {
  id: string;
  name: string;
}

/** Native multi-file picker hosted in Rust; paths are session-allowlisted. */
export async function pickLocalFiles(title?: string): Promise<string[] | null> {
  if (!isDesktopHost()) {
    return null;
  }
  return await invoke<string[] | null>("pick_local_files", {
    title: title ?? null,
  });
}

/** Native directory picker hosted in Rust; folder is an allowed prefix. */
export async function pickLocalDirectory(
  title?: string,
  defaultPath?: string,
): Promise<string | null> {
  if (!isDesktopHost()) {
    return null;
  }
  return await invoke<string | null>("pick_local_directory", {
    title: title ?? null,
    defaultPath: defaultPath === undefined || defaultPath === "" ? null : defaultPath,
  });
}

/** Native save-file picker hosted in Rust; destination is session-allowlisted. */
export async function pickSaveFile(
  title?: string,
  defaultPath?: string,
): Promise<string | null> {
  if (!isDesktopHost()) {
    return null;
  }
  return await invoke<string | null>("pick_save_file", {
    title: title ?? null,
    defaultPath: defaultPath === undefined || defaultPath === "" ? null : defaultPath,
  });
}

/** Native executable picker hosted in Rust; returns an opaque program id only. */
export async function pickLocalProgram(defaultPath?: string): Promise<LocalProgramRef | null> {
  if (!isDesktopHost()) {
    return null;
  }
  return await invoke<LocalProgramRef | null>("pick_local_program", {
    defaultPath: defaultPath === undefined || defaultPath === "" ? null : defaultPath,
  });
}

/** Native image picker hosted in Rust; used for the terminal backdrop. */
export async function pickLocalImage(title?: string): Promise<string | null> {
  if (!isDesktopHost()) {
    return null;
  }
  return await invoke<string | null>("pick_local_image", {
    title: title ?? null,
  });
}

