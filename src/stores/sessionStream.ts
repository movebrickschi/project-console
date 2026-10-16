/**
 * Ordered terminal byte delivery, shared by the SSH and local-console stores.
 *
 * Both speak the same contract: the daemon numbers every chunk, pushes them as
 * events, and keeps a scrollback window that `attach` replays. A terminal
 * registers a sink and this module guarantees it sees each chunk once, in
 * order, whether it arrived live or through a replay.
 */

import { base64ToBytes } from "../utils/base64";

/** Whether the sink is seeing attach replay or a live daemon chunk. */
export type StreamSource = "replay" | "live";

/** What a terminal component hands over to receive bytes. */
export type DataSink = (bytes: Uint8Array, source: StreamSource) => void;

/** Lifecycle callbacks for the replay that backs one registered sink. */
export interface SinkHooks {
  /** A replay round finished; `delivered` counts the chunks it wrote. */
  onReplayed?: (delivered: number) => void;
  /** A replay round failed; the terminal may be missing scrollback. */
  onFailed?: (caught: unknown) => void;
}

/** The shape `ssh.data` and `shell.data` chunks share. */
export interface StreamChunk {
  sessionId: string;
  seq: number;
  dataBase64: string;
}

/** One page of retained scrollback, as the `attach` methods return it. */
export interface AttachPage<Session> {
  session: Session;
  chunks: StreamChunk[];
  /** True when the page was size-limited and another call is needed. */
  more: boolean;
}

export interface SessionStreamOptions<Session> {
  fetchPage: (sessionId: string, afterSeq: number | null) => Promise<AttachPage<Session>>;
  /** Applies the authoritative snapshot that comes back with every page. */
  applySession: (session: Session) => void;
  /** Reports a replay that could not finish. */
  reportError: (caught: unknown) => void;
  /** Gives up on one page after this long (default {@link ATTACH_PAGE_TIMEOUT_MS}). */
  pageTimeoutMs?: number;
  /** Clock for the retry backoff; tests inject a fake. */
  now?: () => number;
}

export interface SessionStream {
  /** Replays retained scrollback from the local watermark onwards. */
  attach: (sessionId: string) => Promise<void>;
  /** Connects a terminal and replays history; returns the disposer. */
  registerSink: (sessionId: string, sink: DataSink, hooks?: SinkHooks) => () => void;
  /** Routes one live chunk. */
  accept: (chunk: StreamChunk) => void;
  /** Drops everything held for a session that is going away. */
  forget: (sessionId: string) => void;
  /** The sessions a terminal is currently watching. */
  watched: () => string[];
}

/**
 * How many live chunks a replay may accumulate before they are let go.
 *
 * They are only held for the length of one attach round trip, so this is far
 * more than a healthy session needs; overflowing just means the flush finds a
 * sequence gap and replays from the daemon instead.
 */
export const MAX_HELD_CHUNKS = 512;

/**
 * How long one replay page may take before the round is treated as failed.
 *
 * Live output is held while a replay runs, so a page that never answers (the
 * daemon used to drop oversized replies outright) froze the terminal for the
 * whole 90 s request timeout. Failing early surfaces the retry notice and lets
 * live output flow again.
 */
export const ATTACH_PAGE_TIMEOUT_MS = 15_000;

/**
 * First pause before live output may re-trigger a replay that just failed;
 * it doubles per consecutive failure up to {@link ATTACH_RETRY_MAX_MS}.
 *
 * Without it every live chunk of a busy TUI started another doomed replay
 * and another error toast, several times a second. An explicit `attach()`
 * (the notice's 重试 button) always runs immediately.
 */
export const ATTACH_RETRY_BASE_MS = 2_000;
export const ATTACH_RETRY_MAX_MS = 60_000;

/** Raised when a replay page did not answer in time. */
export class AttachTimeoutError extends Error {
  constructor(timeoutMs: number) {
    super(`回放终端输出超时（${Math.round(timeoutMs / 1000)} 秒无响应）`);
    this.name = "AttachTimeoutError";
  }
}

function withTimeout<T>(promise: Promise<T>, timeoutMs: number): Promise<T> {
  return new Promise<T>((resolve, reject) => {
    const timer = globalThis.setTimeout(() => {
      reject(new AttachTimeoutError(timeoutMs));
    }, timeoutMs);
    promise.then(
      (value) => {
        globalThis.clearTimeout(timer);
        resolve(value);
      },
      (caught: unknown) => {
        globalThis.clearTimeout(timer);
        reject(caught);
      },
    );
  });
}

export function createSessionStream<Session>(
  options: SessionStreamOptions<Session>,
): SessionStream {
  const sinks = new Map<string, DataSink>();
  const hooksBySession = new Map<string, SinkHooks>();
  /** Highest sequence number already written into each terminal. */
  const watermarks = new Map<string, number>();
  const attaching = new Set<string>();
  /**
   * Bumped every time a terminal (re)registers for a session.
   *
   * A remounted terminal starts from an empty screen and watermark 0. An
   * attach that was already in flight for the previous terminal asked the
   * daemon for chunks after the *old* watermark, so letting it finish would
   * hand the new terminal only the tail and silently drop the history (the
   * "blank pane after switching back" bug). Rounds compare the generation they
   * started with and abandon themselves when it moved.
   */
  const generations = new Map<string, number>();
  /**
   * Live chunks that arrived while a replay owned the stream.
   *
   * Discarding them used to leave the tail of a burst invisible until the
   * session happened to produce more output, because nothing after the replay
   * re-triggered one.
   */
  const held = new Map<string, StreamChunk[]>();
  /**
   * Sessions that need another attach round once the current one finishes:
   * the held buffer overflowed, or a new terminal registered mid-replay.
   * `attach` returns early when `attaching` is set, so the finally block
   * drains this set instead.
   */
  const pendingResync = new Set<string>();
  /** Consecutive failed rounds per session and when live output may retry. */
  const failures = new Map<string, { count: number; retryAt: number }>();
  const now = options.now ?? (() => Date.now());

  function generationOf(sessionId: string): number {
    return generations.get(sessionId) ?? 0;
  }

  /**
   * Writes one chunk in order, replaying from the daemon on a sequence gap.
   * Returns false when a replay took over and the caller should stop.
   */
  function writeChunk(chunk: StreamChunk): boolean {
    const sink = sinks.get(chunk.sessionId);
    if (sink === undefined) {
      return false;
    }
    const watermark = watermarks.get(chunk.sessionId) ?? 0;
    if (chunk.seq <= watermark) {
      return true;
    }
    // Also covers watermark 0: a terminal that never finished its first replay
    // must not jump straight to a live chunk, or the retry would only fetch what
    // comes after it and the scrollback would be gone for good.
    if (chunk.seq > watermark + 1) {
      const failure = failures.get(chunk.sessionId);
      if (failure === undefined || now() >= failure.retryAt) {
        void attach(chunk.sessionId);
      }
      // Cooling down after a failure: skip the chunk. The watermark stays put,
      // so the next replay fetches it from the daemon's scrollback.
      return false;
    }
    sink(base64ToBytes(chunk.dataBase64), "live");
    watermarks.set(chunk.sessionId, chunk.seq);
    return true;
  }

  /** Writes whatever arrived during a replay, in sequence order. */
  function flushHeld(sessionId: string): void {
    const chunks = held.get(sessionId);
    held.delete(sessionId);
    if (chunks === undefined) {
      return;
    }
    chunks.sort((left, right) => left.seq - right.seq);
    for (const chunk of chunks) {
      if (!writeChunk(chunk)) {
        return;
      }
    }
  }

  async function attach(sessionId: string): Promise<void> {
    if (attaching.has(sessionId)) {
      return;
    }
    attaching.add(sessionId);
    const generation = generationOf(sessionId);
    let delivered = 0;
    let failure: { caught: unknown } | null = null;
    try {
      for (;;) {
        const after = watermarks.get(sessionId) ?? 0;
        const page = await withTimeout(
          options.fetchPage(sessionId, after === 0 ? null : after),
          options.pageTimeoutMs ?? ATTACH_PAGE_TIMEOUT_MS,
        );
        options.applySession(page.session);
        if (generationOf(sessionId) !== generation) {
          // A new terminal took over mid-flight; its own round starts below.
          break;
        }
        const sink = sinks.get(sessionId);
        for (const chunk of page.chunks) {
          if (chunk.seq <= (watermarks.get(sessionId) ?? 0)) {
            continue;
          }
          sink?.(base64ToBytes(chunk.dataBase64), "replay");
          watermarks.set(sessionId, chunk.seq);
          delivered += 1;
        }
        if (!page.more) {
          break;
        }
      }
    } catch (caught) {
      failure = { caught };
    } finally {
      attaching.delete(sessionId);
    }

    if (generationOf(sessionId) !== generation) {
      // Stale round: whatever it fetched or held belongs to a terminal that is
      // gone. Start over for the current one from its own watermark.
      held.delete(sessionId);
      pendingResync.delete(sessionId);
      if (sinks.has(sessionId)) {
        void attach(sessionId);
      }
      return;
    }

    const hooks = hooksBySession.get(sessionId);
    if (failure !== null) {
      const count = (failures.get(sessionId)?.count ?? 0) + 1;
      const backoff = Math.min(ATTACH_RETRY_MAX_MS, ATTACH_RETRY_BASE_MS * 2 ** (count - 1));
      failures.set(sessionId, { count, retryAt: now() + backoff });
      if (count === 1) {
        // One toast per failure streak; the in-pane notice stays meanwhile.
        options.reportError(failure.caught);
      }
      if ((watermarks.get(sessionId) ?? 0) === 0) {
        // Nothing replayed yet: flushing held live chunks would advance the
        // watermark past the history and make a retry skip it.
        held.delete(sessionId);
      } else {
        flushHeld(sessionId);
      }
      pendingResync.delete(sessionId);
      hooks?.onFailed?.(failure.caught);
      return;
    }

    failures.delete(sessionId);
    flushHeld(sessionId);
    if (pendingResync.has(sessionId)) {
      pendingResync.delete(sessionId);
      void attach(sessionId);
    }
    hooks?.onReplayed?.(delivered);
  }

  function registerSink(sessionId: string, sink: DataSink, hooks?: SinkHooks): () => void {
    generations.set(sessionId, generationOf(sessionId) + 1);
    sinks.set(sessionId, sink);
    if (hooks === undefined) {
      hooksBySession.delete(sessionId);
    } else {
      hooksBySession.set(sessionId, hooks);
    }
    watermarks.set(sessionId, 0);
    held.delete(sessionId);
    pendingResync.delete(sessionId);
    failures.delete(sessionId);
    // When a round is still in flight for a previous terminal, this call is a
    // no-op; that round notices the generation change and restarts.
    void attach(sessionId);
    return () => {
      if (sinks.get(sessionId) === sink) {
        forget(sessionId);
      }
    };
  }

  function accept(chunk: StreamChunk): void {
    if (!sinks.has(chunk.sessionId)) {
      // No terminal is watching; the daemon's scrollback keeps the bytes until
      // one attaches.
      return;
    }
    if (attaching.has(chunk.sessionId)) {
      const queue = held.get(chunk.sessionId) ?? [];
      if (queue.length < MAX_HELD_CHUNKS) {
        queue.push(chunk);
        held.set(chunk.sessionId, queue);
        return;
      }
      // Overflow would leave a permanent gap; drop the held buffer and mark a
      // pending resync. Calling attach() here is a no-op while attaching is
      // true; the tail of attach() drains pendingResync instead.
      held.delete(chunk.sessionId);
      pendingResync.add(chunk.sessionId);
      return;
    }
    writeChunk(chunk);
  }

  function forget(sessionId: string): void {
    sinks.delete(sessionId);
    hooksBySession.delete(sessionId);
    watermarks.delete(sessionId);
    held.delete(sessionId);
    pendingResync.delete(sessionId);
    failures.delete(sessionId);
    // Any round still in flight belongs to the terminal that just left.
    generations.set(sessionId, generationOf(sessionId) + 1);
  }

  return {
    attach,
    registerSink,
    accept,
    forget,
    watched: () => [...sinks.keys()],
  };
}