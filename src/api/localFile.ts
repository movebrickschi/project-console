import { invoke } from "@tauri-apps/api/core";

import { base64ToBytes, bytesToBase64 } from "../utils/base64";
import { isDesktopHost } from "./client";
import { toDaemonError } from "./errors";
import { ErrorCode } from "./generated";

/** Bytes read or written per ZMODEM disk call. */
export const LOCAL_FILE_CHUNK_BYTES = 64 * 1024;
/** Safety cap so a runaway transfer cannot fill the disk unnoticed. */
export const LOCAL_FILE_MAX_BYTES = 512 * 1024 * 1024;

export interface LocalFileStat {
  path: string;
  name: string;
  size: number;
}

function hostUnavailable(): never {
  throw {
    code: ErrorCode.ServerUnavailable,
    message: "桌面宿主不可用：请通过项目控制台应用打开此界面。",
  };
}

async function call<T>(command: string, args: Record<string, unknown>): Promise<T> {
  if (!isDesktopHost()) {
    hostUnavailable();
  }
  try {
    return await invoke<T>(command, args);
  } catch (error) {
    throw toDaemonError(error);
  }
}

/** Reads size and base name of a user-picked local file. */
export async function statLocalFile(path: string): Promise<LocalFileStat> {
  return call<LocalFileStat>("stat_local_file", { path });
}

/** Reads one slice of a local file as raw bytes. */
export async function readLocalFileChunk(
  path: string,
  offset: number,
  length: number,
): Promise<Uint8Array> {
  const encoded = await call<string>("read_local_file_chunk", { path, offset, length });
  return base64ToBytes(encoded);
}

/** Creates or truncates a file at a user-picked path. */
export async function createLocalFile(path: string): Promise<void> {
  await call<void>("create_local_file", { path });
}

/** Appends one chunk to a file previously created for a download. */
export async function appendLocalFile(path: string, bytes: Uint8Array): Promise<void> {
  await call<void>("append_local_file", { path, dataBase64: bytesToBase64(bytes) });
}

/**
 * Joins a save directory and a sanitized file name, uniquifying if the
 * destination already exists.
 */
export async function joinSavePath(directory: string, fileName: string): Promise<string> {
  return call<string>("join_save_path", { directory, fileName });
}

/** Unique temp path used when a remote file is opened with a local program. */
export async function prepareOpenCachePath(fileName: string): Promise<string> {
  return call<string>("prepare_open_cache_path", { fileName });
}

/** Opens a local file with the OS default app, or a previously picked `programId`. */
export async function openLocalPath(path: string, programId?: string): Promise<void> {
  await call<void>("open_local_path", {
    path,
    programId: programId === undefined || programId === "" ? null : programId,
  });
}

/** Removes an allowlisted local file (used to discard partial ZMODEM downloads). */
export async function removeLocalFile(path: string): Promise<void> {
  await call<void>("remove_local_file", { path });
}

/**
 * Returns the subset of `programIds` that the desktop host can still resolve.
 * Ids that vanished after a restart are omitted so the UI can drop them.
 */
export async function filterKnownProgramIds(programIds: string[]): Promise<string[]> {
  if (!isDesktopHost() || programIds.length === 0) {
    return [];
  }
  return call<string[]>("filter_known_program_ids", { programIds });
}
