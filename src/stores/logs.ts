import { defineStore } from "pinia";
import { computed, ref, watch } from "vue";

import { api } from "../api/client";
import { toDaemonError, type DaemonError } from "../api/errors";
import type { LogEntry, LogStream, RunId, SubscriptionId } from "../api/generated";
import { stripAnsi } from "../utils/ansi";
import { useConnectionStore } from "./connection";

/** Rows kept per run; older rows are dropped from the view, not from disk. */
const MAX_BUFFER_ENTRIES = 20_000;
const HISTORY_LIMIT = 2_000;
const BACKFILL_LIMIT = 5_000;
const FLUSH_INTERVAL_MS = 60;

export interface LogRow {
  seq: number;
  stream: LogStream;
  occurredAt: string;
  text: string;
  /** Search index: escape-free lowercase text. */
  plain: string;
}

export interface LogGapMarker {
  firstMissingSeq: number;
  lastMissingSeq: number;
}

function toRow(entry: LogEntry): LogRow {
  const plain = stripAnsi(entry.text);
  return {
    seq: entry.seq,
    stream: entry.stream,
    occurredAt: entry.occurredAt,
    text: entry.text,
    plain: plain.toLocaleLowerCase(),
  };
}

/**
 * Returns `incoming` when it is an ordered continuation of `highestSeq`, and
 * `null` when anything repeats or arrives out of order.
 */
function continuesAfter(incoming: LogRow[], highestSeq: number): LogRow[] | null {
  let previous = highestSeq;
  for (const row of incoming) {
    if (row.seq <= previous) {
      return null;
    }
    previous = row.seq;
  }
  return incoming;
}

/** Drops rows whose sequence number is already held or repeated in the batch. */
function withoutKnownSequences(existing: LogRow[], incoming: LogRow[]): LogRow[] {
  const seen = new Set(existing.map((row) => row.seq));
  return incoming.filter((row) => {
    if (seen.has(row.seq)) {
      return false;
    }
    seen.add(row.seq);
    return true;
  });
}

/**
 * Log viewer state for one run at a time.
 *
 * Live batches are queued and flushed on a timer so a flooding process never
 * triggers one reactive update per line. Sequence numbers drive de-duplication,
 * ordering and gap recovery, so overlapping history and live data is safe.
 */
export const useLogsStore = defineStore("logs", () => {
  const connection = useConnectionStore();

  const runId = ref<RunId | null>(null);
  const rows = ref<LogRow[]>([]);
  const gaps = ref<LogGapMarker[]>([]);
  const loading = ref(false);
  const error = ref<DaemonError | null>(null);
  const subscriptionId = ref<SubscriptionId | null>(null);
  const droppedBatches = ref(0);
  const truncated = ref(false);

  let pending: LogRow[] = [];
  let flushTimer: number | null = null;
  let generation = 0;
  let highestSeq = 0;
  let backfilling = false;

  const rowCount = computed(() => rows.value.length);
  const lastSeq = computed(() => rows.value.at(-1)?.seq ?? 0);

  function resetBuffers(): void {
    pending = [];
    if (flushTimer !== null) {
      window.clearTimeout(flushTimer);
      flushTimer = null;
    }
    rows.value = [];
    gaps.value = [];
    highestSeq = 0;
    truncated.value = false;
    droppedBatches.value = 0;
  }

  /** Merges rows in sequence order, dropping duplicates. */
  function merge(incoming: LogRow[]): void {
    if (incoming.length === 0) {
      return;
    }
    const existing = rows.value;
    // A live batch continues where the view left off, so it needs no comparison
    // against the rows already held. Only backfill and reconnect can overlap,
    // and those fall back to the full check below.
    const appended = continuesAfter(incoming, existing.at(-1)?.seq ?? 0);
    const appendOnly = appended !== null;
    const additions = appended ?? withoutKnownSequences(existing, incoming);
    if (additions.length === 0) {
      return;
    }
    const next = existing.concat(additions);
    if (!appendOnly) {
      // Backfilled ranges arrive out of order; sequence order is authoritative.
      next.sort((left, right) => left.seq - right.seq);
    }
    if (next.length > MAX_BUFFER_ENTRIES) {
      next.splice(0, next.length - MAX_BUFFER_ENTRIES);
      truncated.value = true;
    }
    rows.value = next;
    highestSeq = Math.max(highestSeq, next.at(-1)?.seq ?? 0);
  }

  function scheduleFlush(): void {
    if (flushTimer !== null) {
      return;
    }
    flushTimer = window.setTimeout(() => {
      flushTimer = null;
      flush();
    }, FLUSH_INTERVAL_MS);
  }

  /** Applies every queued batch in one reactive update. */
  function flush(): void {
    if (pending.length === 0) {
      return;
    }
    const batch = pending;
    pending = [];
    merge(batch);
  }

  function recordGap(marker: LogGapMarker): void {
    const known = gaps.value.some(
      (gap) =>
        gap.firstMissingSeq === marker.firstMissingSeq &&
        gap.lastMissingSeq === marker.lastMissingSeq,
    );
    if (!known) {
      gaps.value = [...gaps.value, marker].sort(
        (left, right) => left.firstMissingSeq - right.firstMissingSeq,
      );
    }
  }

  /** Re-reads whatever the push stream missed for the current run. */
  async function backfill(afterSeq: number): Promise<void> {
    const current = runId.value;
    if (current === null || backfilling) {
      return;
    }
    backfilling = true;
    const token = generation;
    try {
      const result = await api.tailLogs({
        runId: current,
        afterSeq,
        limit: BACKFILL_LIMIT,
      });
      if (token !== generation) {
        return;
      }
      merge(result.entries.map(toRow));
      if (result.gap !== null) {
        recordGap({
          firstMissingSeq: result.gap.firstMissingSeq,
          lastMissingSeq: result.gap.lastMissingSeq,
        });
      }
    } catch (caught) {
      error.value = toDaemonError(caught);
    } finally {
      backfilling = false;
    }
  }

  /** `connection.daemonEpoch` the current subscription was made under. */
  let subscribedEpoch = -1;

  async function unsubscribe(): Promise<void> {
    const current = subscriptionId.value;
    subscriptionId.value = null;
    if (current === null) {
      return;
    }
    try {
      await api.unsubscribe({ subscriptionId: current });
    } catch {
      // A dropped connection already invalidated the subscription.
    }
  }

  /**
   * Switches the viewer to `next`.
   *
   * The live subscription is installed before the history tail so nothing can
   * slip through in between; duplicates are removed by sequence number.
   */
  async function openRun(next: RunId | null): Promise<void> {
    if (runId.value === next && subscriptionId.value !== null) {
      return;
    }
    generation += 1;
    const token = generation;
    await unsubscribe();
    resetBuffers();
    error.value = null;
    runId.value = next;
    if (next === null) {
      return;
    }

    loading.value = true;
    try {
      const subscription = await api.subscribe({ topics: ["logs"], runIds: [next] });
      if (token !== generation) {
        await api.unsubscribe({ subscriptionId: subscription.subscriptionId }).catch(() => {});
        return;
      }
      subscriptionId.value = subscription.subscriptionId;
      subscribedEpoch = connection.daemonEpoch;

      const history = await api.tailLogs({ runId: next, afterSeq: null, limit: HISTORY_LIMIT });
      if (token !== generation) {
        return;
      }
      merge(history.entries.map(toRow));
      if (history.gap !== null) {
        recordGap({
          firstMissingSeq: history.gap.firstMissingSeq,
          lastMissingSeq: history.gap.lastMissingSeq,
        });
      }
    } catch (caught) {
      if (token === generation) {
        error.value = toDaemonError(caught);
      }
    } finally {
      if (token === generation) {
        loading.value = false;
      }
    }
  }

  /** Clears the local view only; disk history and the daemon are untouched. */
  function clearView(): void {
    pending = [];
    rows.value = [];
    gaps.value = [];
    truncated.value = true;
  }

  connection.addEventListener((notification) => {
    const current = runId.value;
    if (current === null) {
      return;
    }
    if (notification.type === "log.appended") {
      const batch = notification.payload.batch;
      if (batch.runId !== current) {
        return;
      }
      const first = batch.entries[0]?.seq ?? 0;
      // A jump means the push stream lost entries; read them back by sequence.
      if (first > highestSeq + 1 && highestSeq > 0) {
        void backfill(highestSeq);
      }
      pending = pending.concat(batch.entries.map(toRow));
      scheduleFlush();
      return;
    }
    if (notification.type === "log.gap" && notification.payload.gap.runId === current) {
      recordGap({
        firstMissingSeq: notification.payload.gap.firstMissingSeq,
        lastMissingSeq: notification.payload.gap.lastMissingSeq,
      });
      void backfill(Math.max(0, notification.payload.gap.firstMissingSeq - 1));
      return;
    }
    if (notification.type === "events.dropped") {
      droppedBatches.value += notification.payload.count;
      void backfill(highestSeq);
    }
  });

  // A new session invalidates the old subscription; re-open the same run.
  watch(
    () => connection.sessionEpoch,
    () => {
      const current = runId.value;
      if (current === null) {
        return;
      }
      if (subscriptionId.value !== null && subscribedEpoch === connection.daemonEpoch) {
        // Same daemon session (`events.dropped`): the subscription is still
        // live and the dropped handler backfills; re-opening would leak it.
        return;
      }
      subscriptionId.value = null;
      runId.value = null;
      void openRun(current);
    },
  );

  return {
    runId,
    rows,
    gaps,
    loading,
    error,
    subscriptionId,
    droppedBatches,
    truncated,
    rowCount,
    lastSeq,
    openRun,
    clearView,
    backfill,
    flush,
  };
});
