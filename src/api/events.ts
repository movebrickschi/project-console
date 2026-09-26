import { listen, type UnlistenFn } from "@tauri-apps/api/event";

import type { ConnectionStatus, EventNotification } from "./generated";
import { isDesktopHost } from "./client";

const DAEMON_EVENT = "daemon-event";
const DAEMON_STATUS_EVENT = "daemon-status";

type EventHandler = (notification: EventNotification) => void;
type StatusHandler = (status: ConnectionStatus) => void;

const eventHandlers = new Set<EventHandler>();
const statusHandlers = new Set<StatusHandler>();
let bridge: Promise<UnlistenFn[]> | null = null;
let bridgeUnlisten: UnlistenFn[] | null = null;

/**
 * Starts the single WebView listener pair shared by every store.
 *
 * Notifications are only a latency optimization: authoritative state always
 * comes from snapshot RPCs, so a missed event can never corrupt the UI.
 */
export function startDaemonBridge(): Promise<UnlistenFn[]> {
  if (bridge !== null) {
    return bridge;
  }
  if (!isDesktopHost()) {
    bridge = Promise.resolve([]);
    return bridge;
  }
  bridge = Promise.all([
    listen<EventNotification>(DAEMON_EVENT, (event) => {
      for (const handler of eventHandlers) {
        handler(event.payload);
      }
    }),
    listen<ConnectionStatus>(DAEMON_STATUS_EVENT, (event) => {
      for (const handler of statusHandlers) {
        handler(event.payload);
      }
    }),
  ]).then((fns) => {
    bridgeUnlisten = fns;
    return fns;
  });
  return bridge;
}

/** Drops the bridge and every handler. Used by tests between mounts. */
export function resetDaemonBridge(): void {
  const pendingPromise = bridge;
  const ready = bridgeUnlisten;
  bridgeUnlisten = null;
  bridge = null;
  if (ready !== null) {
    for (const unlisten of ready) {
      unlisten();
    }
  } else if (pendingPromise !== null) {
    void pendingPromise.then((fns) => {
      for (const unlisten of fns) {
        unlisten();
      }
    });
  }
  eventHandlers.clear();
  statusHandlers.clear();
}

/** Registers a daemon notification handler and returns its disposer. */
export function onDaemonEvent(handler: EventHandler): () => void {
  eventHandlers.add(handler);
  return () => {
    eventHandlers.delete(handler);
  };
}

/** Registers a connection status handler and returns its disposer. */
export function onConnectionStatus(handler: StatusHandler): () => void {
  statusHandlers.add(handler);
  return () => {
    statusHandlers.delete(handler);
  };
}
