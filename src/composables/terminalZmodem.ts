import { ref, type Ref } from "vue";

import Zmodem from "zmodem.js/src/zmodem_browser";
import type {
  ZmodemDetection,
  ZmodemOffer,
  ZmodemSession,
  ZmodemTransfer,
} from "zmodem.js/src/zmodem_browser";

import { pickFiles as pickFilesDialog, pickSaveDirectory as pickSaveDirectoryDialog } from "../api/dialog";
import { isDesktopHost } from "../api/client";
import {
  LOCAL_FILE_CHUNK_BYTES,
  LOCAL_FILE_MAX_BYTES,
  appendLocalFile,
  createLocalFile,
  joinSavePath,
  readLocalFileChunk,
  removeLocalFile,
  statLocalFile,
} from "../api/localFile";
import { formatBytes } from "../utils/format";
import { sanitizeTransferName } from "../utils/zmodemPath";
import type { StreamSource } from "../stores/sessionStream";

export type ZmodemDirection = "send" | "receive";

export interface ZmodemProgress {
  direction: ZmodemDirection;
  fileName: string;
  transferredBytes: number;
  totalBytes: number | null;
  fileIndex: number;
  fileCount: number;
}

export interface TerminalZmodemOptions {
  send: (bytes: Uint8Array) => Promise<boolean>;
  write: (bytes: Uint8Array) => void;
  notify: (kind: "info" | "success" | "error", message: string) => void;
  pickFiles?: () => Promise<string[] | null>;
  pickSaveDirectory?: (defaultPath?: string) => Promise<string | null>;
  desktop?: () => boolean;
}

export interface TerminalZmodem {
  active: Ref<boolean>;
  progress: Ref<ZmodemProgress | null>;
  consume: (bytes: Uint8Array, source?: StreamSource) => void;
  handleInput: (data: string) => boolean;
  cancel: () => void;
  dispose: () => void;
}

/** Last folder used for an incoming `sz`; reused as the next picker default. */
let lastSaveDirectory: string | null = null;

export function zmodemProgressLabel(progress: ZmodemProgress): string {
  const verb = progress.direction === "send" ? "发送" : "接收";
  const total = progress.totalBytes;
  const size =
    total === null || total === 0
      ? formatBytes(progress.transferredBytes)
      : `${formatBytes(progress.transferredBytes)} / ${formatBytes(total)}`;
  return `ZMODEM ${verb} · ${progress.fileName} · ${size}`;
}

function asBytes(octets: number[] | Uint8Array): Uint8Array {
  return octets instanceof Uint8Array ? octets : Uint8Array.from(octets);
}

/**
 * Intercepts ZMODEM (`sz` / `rz`) on a terminal byte stream.
 *
 * Replay bytes skip the sentry so a historical transfer cannot open a dialog
 * or talk to the live peer. Live bytes go through zmodem.js; file I/O uses
 * native pickers plus host-side read/write commands.
 */
export function useTerminalZmodem(options: TerminalZmodemOptions): TerminalZmodem {
  const active = ref(false);
  const progress = ref<ZmodemProgress | null>(null);

  const pickFiles = options.pickFiles ?? pickFilesDialog;
  const pickSaveDirectory = options.pickSaveDirectory ?? pickSaveDirectoryDialog;
  const desktop = options.desktop ?? isDesktopHost;

  let session: ZmodemSession | null = null;
  let cancelled = false;
  let finishedFiles = 0;
  let outbound = Promise.resolve();

  const sentry = new Zmodem.Sentry({
    to_terminal: (octets) => {
      options.write(asBytes(octets));
    },
    sender: (octets) => {
      enqueueSend(asBytes(octets));
    },
    on_detect: (detection) => {
      void onDetect(detection);
    },
    on_retract: () => {
      if (session === null) {
        clearProgress();
      }
    },
  });

  function enqueueSend(bytes: Uint8Array): void {
    outbound = outbound
      .then(async () => {
        if (cancelled) {
          return;
        }
        const ok = await options.send(bytes);
        if (!ok) {
          abortSession();
        }
      })
      .catch(() => {
        abortSession();
      });
  }

  function abortSession(): void {
    cancelled = true;
    const current = session;
    session = null;
    if (current !== null && !current.aborted()) {
      try {
        current.abort();
      } catch {
        // Already closed or the sender rejected a late packet.
      }
    }
    clearProgress();
  }

  function clearProgress(): void {
    active.value = false;
    progress.value = null;
  }

  function begin(direction: ZmodemDirection, fileName: string): void {
    active.value = true;
    cancelled = false;
    finishedFiles = 0;
    progress.value = {
      direction,
      fileName,
      transferredBytes: 0,
      totalBytes: null,
      fileIndex: 0,
      fileCount: 0,
    };
  }

  function updateProgress(next: Partial<ZmodemProgress>): void {
    const current = progress.value;
    if (current === null) {
      return;
    }
    progress.value = { ...current, ...next };
  }

  async function onDetect(detection: ZmodemDetection): Promise<void> {
    if (!desktop()) {
      detection.deny();
      options.notify("info", "当前环境无法收发 ZMODEM 文件");
      return;
    }
    // A previous transfer's cancel must not swallow this session's handshake.
    cancelled = false;
    const next = detection.confirm();
    session = next;
    next.on("session_end", () => {
      const count = finishedFiles;
      session = null;
      clearProgress();
      if (!cancelled && count > 0) {
        const label = next.type === "send" ? "已发送" : "已接收";
        options.notify("success", count === 1 ? `${label} 1 个文件` : `${label} ${count} 个文件`);
      }
    });
    try {
      if (next.type === "send") {
        await sendPickedFiles(next);
      } else {
        await receiveOfferedFiles(next);
      }
    } catch (error) {
      if (!cancelled) {
        options.notify("error", error instanceof Error ? error.message : "ZMODEM 传输失败");
      }
      abortSession();
    }
  }

  async function sendPickedFiles(current: ZmodemSession): Promise<void> {
    begin("send", "选择要发送的文件…");
    const paths = await pickFiles();
    if (cancelled) {
      return;
    }
    if (paths === null || paths.length === 0) {
      cancelled = true;
      try {
        await current.close();
      } catch {
        abortSession();
      }
      options.notify("info", "已取消发送");
      return;
    }
    let remainingBytes = 0;
    const files: Array<{ path: string; name: string; size: number }> = [];
    for (const path of paths) {
      const stat = await statLocalFile(path);
      if (stat.size > LOCAL_FILE_MAX_BYTES) {
        throw new Error(`「${stat.name}」超过 512 MiB，请改用文件管理传输`);
      }
      files.push({ path: stat.path, name: sanitizeTransferName(stat.name), size: stat.size });
      remainingBytes += stat.size;
    }
    for (const [index, file] of files.entries()) {
      if (cancelled) {
        return;
      }
      updateProgress({
        fileName: file.name,
        fileIndex: index + 1,
        fileCount: files.length,
        transferredBytes: 0,
        totalBytes: file.size,
      });
      const transfer = await current.send_offer({
        name: file.name,
        size: file.size,
        files_remaining: files.length - index,
        bytes_remaining: remainingBytes,
      });
      remainingBytes -= file.size;
      if (transfer === undefined) {
        continue;
      }
      await sendTransfer(file.path, file.size, transfer);
      finishedFiles += 1;
    }
    if (!cancelled) {
      await current.close();
    }
  }

  async function sendTransfer(
    path: string,
    size: number,
    transfer: ZmodemTransfer,
  ): Promise<void> {
    if (size === 0) {
      await transfer.end();
      return;
    }
    let offset = 0;
    while (offset < size) {
      if (cancelled) {
        return;
      }
      const chunk = await readLocalFileChunk(
        path,
        offset,
        Math.min(LOCAL_FILE_CHUNK_BYTES, size - offset),
      );
      offset += chunk.length;
      if (offset >= size) {
        await transfer.end(chunk);
      } else {
        transfer.send(chunk);
      }
      updateProgress({ transferredBytes: offset, totalBytes: size });
    }
  }

  async function receiveOfferedFiles(current: ZmodemSession): Promise<void> {
    begin("receive", "选择保存位置…");
    let saveDirectory: string | null = null;
    current.on("offer", (offer) => {
      // The offer handler runs outside onDetect's try, so a failed create or
      // write must end the session here instead of becoming an unhandled
      // rejection that leaves the transfer bar stuck.
      acceptOffer(offer).catch((error: unknown) => {
        if (!cancelled) {
          options.notify("error", error instanceof Error ? error.message : "ZMODEM 传输失败");
        }
        abortSession();
      });
    });

    async function acceptOffer(offer: ZmodemOffer): Promise<void> {
      if (cancelled) {
        offer.skip();
        return;
      }
      const details = offer.get_details();
      const fileName = sanitizeTransferName(details.name ?? "download");
      if (saveDirectory === null) {
        const picked =
          lastSaveDirectory === null
            ? await pickSaveDirectory()
            : await pickSaveDirectory(lastSaveDirectory);
        if (cancelled) {
          offer.skip();
          return;
        }
        if (picked === null || picked === "") {
          cancelled = true;
          offer.skip();
          options.notify("info", "已取消接收");
          return;
        }
        saveDirectory = picked;
        lastSaveDirectory = picked;
      }
      const size = typeof details.size === "number" ? details.size : null;
      if (size !== null && size > LOCAL_FILE_MAX_BYTES) {
        options.notify("error", `「${fileName}」超过 512 MiB，已跳过`);
        offer.skip();
        return;
      }
      const destination = await joinSavePath(saveDirectory, fileName);
      const savedName = destination.split(/[/\\]/).pop() ?? fileName;
      if (savedName !== fileName) {
        options.notify("info", `「${fileName}」已存在，已另存为「${savedName}」`);
      }
      await createLocalFile(destination);
      updateProgress({
        fileName: savedName,
        fileIndex: finishedFiles + 1,
        fileCount: typeof details.files_remaining === "number" ? details.files_remaining + finishedFiles : 0,
        transferredBytes: 0,
        totalBytes: size,
      });
      let writeChain = Promise.resolve();
      let writeFailed: unknown = null;
      // A peer that omits the size (or lies about it) is still held to the cap.
      let receivedBytes = 0;
      try {
        await offer.accept({
          on_input: (payload) => {
            if (cancelled) {
              return;
            }
            const bytes = asBytes(payload);
            receivedBytes += bytes.length;
            if (receivedBytes > LOCAL_FILE_MAX_BYTES) {
              writeFailed = new Error(`「${savedName}」超过 512 MiB，已停止接收`);
              cancelled = true;
              return;
            }
            writeChain = writeChain
              .then(() => {
                if (cancelled) {
                  return;
                }
                return appendLocalFile(destination, bytes);
              })
              .catch((error) => {
                writeFailed = error;
                cancelled = true;
              });
            updateProgress({ transferredBytes: offer.get_offset(), totalBytes: size });
          },
        });
        await writeChain;
        if (cancelled || writeFailed !== null) {
          try {
            await removeLocalFile(destination);
          } catch {
            // Best-effort cleanup of the partial download.
          }
          if (writeFailed !== null) {
            throw writeFailed;
          }
          return;
        }
        finishedFiles += 1;
      } catch (error) {
        try {
          await removeLocalFile(destination);
        } catch {
          // Best-effort cleanup of the partial download.
        }
        throw error;
      }
    }

    await current.start();
  }

  function consume(bytes: Uint8Array, source: StreamSource = "live"): void {
    if (source === "replay") {
      options.write(bytes);
      return;
    }
    try {
      sentry.consume(bytes);
    } catch (error) {
      if (!active.value) {
        options.write(bytes);
      } else if (!cancelled) {
        options.notify("error", error instanceof Error ? error.message : "ZMODEM 传输失败");
      }
      abortSession();
    }
  }

  function handleInput(data: string): boolean {
    if (!active.value) {
      return true;
    }
    if (data === "\u0003") {
      cancel();
    }
    return false;
  }

  function cancel(): void {
    if (!active.value && session === null) {
      return;
    }
    cancelled = true;
    abortSession();
    options.notify("info", "已取消传输");
  }

  function dispose(): void {
    if (session !== null) {
      abortSession();
    }
  }

  return {
    active,
    progress,
    consume,
    handleInput,
    cancel,
    dispose,
  };
}
