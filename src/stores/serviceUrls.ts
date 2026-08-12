import { defineStore } from "pinia";
import { ref, watch } from "vue";

import { api } from "../api/client";
import type { CommandId, Run, RunId } from "../api/generated";
import { extractServiceUrls } from "../utils/serviceUrl";
import { isActiveRun, useRunsStore } from "./runs";

/** Enough of the opening output to cover even a verbose startup banner. */
const HEAD_LIMIT = 400;
/**
 * Reads from the very first entry. `logs.tail` returns the newest lines when no
 * sequence is given, and a server that has been serving requests for a while
 * has long since pushed its address out of that window.
 */
const FROM_START_OF_LOG = 0;
/**
 * A server binds and prints its address a moment after it is spawned, and a
 * slow one can take seconds. Re-reading the tail on this schedule finds the
 * address without subscribing to a run nobody is watching.
 */
const PROBE_DELAYS_MS = [0, 800, 2_000, 4_000, 8_000];

interface Detected {
  runId: RunId;
  urls: string[];
}

function sleep(milliseconds: number): Promise<void> {
  return new Promise((resolve) => {
    window.setTimeout(resolve, milliseconds);
  });
}

/**
 * Addresses that running commands announced in their own output.
 *
 * Nothing here is persisted or configured: a run's log is the only source, so
 * the console shows a link exactly when the service itself claims to serve one.
 */
export const useServiceUrlsStore = defineStore("serviceUrls", () => {
  const runs = useRunsStore();

  const byCommand = ref<Record<string, Detected>>({});
  const probing = new Set<string>();

  function urls(commandId: CommandId): string[] {
    return byCommand.value[commandId]?.urls ?? [];
  }

  function forget(commandId: CommandId): void {
    if (byCommand.value[commandId] === undefined) {
      return;
    }
    const next = { ...byCommand.value };
    delete next[commandId];
    byCommand.value = next;
  }

  async function probe(run: Run): Promise<void> {
    if (probing.has(run.id)) {
      return;
    }
    probing.add(run.id);
    try {
      for (const delay of PROBE_DELAYS_MS) {
        if (delay > 0) {
          await sleep(delay);
        }
        // Abandon the schedule once this run stops owning the command.
        const active = runs.active(run.commandId);
        if (active === null || active.id !== run.id) {
          return;
        }
        let lines: string[];
        try {
          const result = await api.tailLogs({
            runId: run.id,
            afterSeq: FROM_START_OF_LOG,
            limit: HEAD_LIMIT,
          });
          lines = result.entries.map((entry) => entry.text);
        } catch {
          // A dropped connection re-probes through the reconnect watcher.
          return;
        }
        const found = extractServiceUrls(lines);
        if (found.length > 0) {
          byCommand.value = { ...byCommand.value, [run.commandId]: { runId: run.id, urls: found } };
          return;
        }
      }
    } finally {
      probing.delete(run.id);
    }
  }

  // A command's link belongs to one run: a restart must re-detect it, and a
  // stopped command must not keep advertising an address nobody serves.
  watch(
    () => runs.byCommand,
    (history) => {
      for (const [commandId, list] of Object.entries(history)) {
        const active = list.find((run) => isActiveRun(run)) ?? null;
        if (active === null) {
          forget(commandId);
        } else if (byCommand.value[commandId]?.runId !== active.id) {
          void probe(active);
        }
      }
    },
    { deep: true },
  );

  return { byCommand, urls, forget, probe };
});
