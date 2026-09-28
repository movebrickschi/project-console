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
}

export interface SessionStream {
  /** Replays retained scrollback from the local watermark onwards. */
  attach: (sessionId: string) => Promise<void>;
  /** Connects a terminal and replays history; returns the disposer. */
  registerSink: (sessionId: string, sink: DataSink) => () => void;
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

export function createSessionStream<Session>(
  options: SessionStreamOptions<Session>,
): SessionStream {
  const sinks = new Map<string, DataSink>();
  /** Highest sequence number already written into each terminal. */
  const watermarks = new Map<string, number>();
  const attaching = new Set<string>();
  /**
   * Live chunks that arrived while a replay owned the stream.
   *
   * Discarding them used to leave the tail of a burst invisible until the
   * session happened to produce more output, because nothing after the replay
   * re-triggered one.
   */
  const held = new Map<string, StreamChunk[]>();
  /**
   * Sessions that overflowed the held buffer while an attach was already in
   * flight. `attach` returns early when `attaching` is set, so overflow must
   * schedule another round via this flag once the current one finishes.
   */
  const pendingResync = new Set<string>();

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
    if (watermark > 0 && chunk.seq > watermark + 1) {
      void attach(chunk.sessionId);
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
    try {
      for (;;) {
        const after = watermarks.get(sessionId) ?? 0;
        const page = await options.fetchPage(sessionId, after === 0 ? null : after);
        options.applySession(page.session);
        const sink = sinks.get(sessionId);
        for (const chunk of page.chunks) {
          if (chunk.seq <= (watermarks.get(sessionId) ?? 0)) {
            continue;
          }
          sink?.(base64ToBytes(chunk.dataBase64), "replay");
          watermarks.set(sessionId, chunk.seq);
        }
        if (!page.more) {
          break;
        }
      }
    } catch (caught) {
      options.reportError(caught);
    } finally {
      attaching.delete(sessionId);
      flushHeld(sessionId);
      if (pendingResync.has(sessionId)) {
        pendingResync.delete(sessionId);
        void attach(sessionId);
      }
    }
  }

  function registerSink(sessionId: string, sink: DataSink): () => void {
    sinks.set(sessionId, sink);
    watermarks.set(sessionId, 0);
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
      // true; the finally block above drains pendingResync instead.
      held.delete(chunk.sessionId);
      pendingResync.add(chunk.sessionId);
      return;
    }
    writeChunk(chunk);
  }

  function forget(sessionId: string): void {
    sinks.delete(sessionId);
    watermarks.delete(sessionId);
    held.delete(sessionId);
    pendingResync.delete(sessionId);
  }

  return {
    attach,
    registerSink,
    accept,
    forget,
    watched: () => [...sinks.keys()],
  };
}
