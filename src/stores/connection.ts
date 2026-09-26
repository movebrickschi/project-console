import { defineStore } from "pinia";
import { computed, ref } from "vue";

import { api, fetchConnectionStatus, isDesktopHost, requestReconnect } from "../api/client";
import { toDaemonError } from "../api/errors";
import { onConnectionStatus, onDaemonEvent, startDaemonBridge } from "../api/events";
import type {
  ConnectionStatus,
  DaemonHealth,
  EventNotification,
  SubscriptionId,
} from "../api/generated";
import { useUiStore } from "./ui";

const GLOBAL_TOPICS = ["projects", "commands", "runs", "daemon"] as const;

function initialStatus(): ConnectionStatus {
  return {
    state: isDesktopHost() ? "connecting" : "unavailable",
    attempt: 0,
    protocolVersion: null,
    daemonVersion: null,
    sessionId: null,
    daemonPid: null,
    incompatible: false,
    message: isDesktopHost() ? null : "桌面宿主不可用",
  };
}

type EventListener = (notification: EventNotification) => void;

/**
 * Owns the connection lifecycle seen by the UI.
 *
 * `sessionEpoch` increments for every fresh authenticated session; stores watch
 * it to reload authoritative snapshots instead of trusting event continuity.
 */
export const useConnectionStore = defineStore("connection", () => {
  const ui = useUiStore();
  const status = ref<ConnectionStatus>(initialStatus());
  const sessionEpoch = ref(0);
  const subscriptionId = ref<SubscriptionId | null>(null);
  const health = ref<DaemonHealth | null>(null);
  const droppedEvents = ref(0);
  const initialized = ref(false);

  const isConnected = computed(() => status.value.state === "connected");
  const stateLabel = computed(() => {
    switch (status.value.state) {
      case "connected":
        return "已连接";
      case "connecting":
        return "连接中";
      case "reconnecting":
        return "重连中";
      default:
        return "不可用";
    }
  });
  const stateVariant = computed(() => {
    switch (status.value.state) {
      case "connected":
        return "running" as const;
      case "unavailable":
        return "error" as const;
      default:
        return "warn" as const;
    }
  });

  const listeners = new Set<EventListener>();

  /** Lets feature stores observe notifications without duplicating listeners. */
  function addEventListener(listener: EventListener): () => void {
    listeners.add(listener);
    return () => {
      listeners.delete(listener);
    };
  }

  function handleEvent(notification: EventNotification): void {
    if (notification.type === "daemon.health") {
      health.value = notification.payload.health;
    }
    if (notification.type === "events.dropped") {
      // The stream fell behind; snapshots must be reloaded.
      droppedEvents.value += notification.payload.count;
      sessionEpoch.value += 1;
    }
    for (const listener of listeners) {
      listener(notification);
    }
  }

  async function subscribeTopics(): Promise<void> {
    try {
      const result = await api.subscribe({ topics: [...GLOBAL_TOPICS], runIds: [] });
      subscriptionId.value = result.subscriptionId;
    } catch (error) {
      ui.reportError(toDaemonError(error), "订阅守护进程事件失败");
    }
  }

  function apply(next: ConnectionStatus): void {
    const previous = status.value;
    status.value = next;
    if (next.state !== "connected") {
      subscriptionId.value = null;
      return;
    }
    const isNewSession =
      previous.state !== "connected" || previous.sessionId !== next.sessionId;
    if (isNewSession) {
      void subscribeTopics();
      // Bumping the epoch makes every mounted store reload its snapshot.
      sessionEpoch.value += 1;
    }
  }

  let listenersBound = false;

  /** Starts the WebView bridge and reads the current status once. */
  async function initialize(): Promise<void> {
    if (initialized.value) {
      return;
    }
    if (!listenersBound) {
      onConnectionStatus(apply);
      onDaemonEvent(handleEvent);
      listenersBound = true;
    }
    await startDaemonBridge();
    try {
      apply(await fetchConnectionStatus());
      initialized.value = true;
    } catch (error) {
      ui.reportError(toDaemonError(error), "读取连接状态失败");
    }
  }

  function waitUntilConnected(timeoutMs: number): Promise<boolean> {
    if (isConnected.value) {
      return Promise.resolve(true);
    }
    return new Promise((resolve) => {
      const started = Date.now();
      const timer = window.setInterval(() => {
        if (isConnected.value) {
          window.clearInterval(timer);
          resolve(true);
          return;
        }
        if (Date.now() - started >= timeoutMs) {
          window.clearInterval(timer);
          resolve(isConnected.value);
        }
      }, 50);
    });
  }

  async function reconnect(): Promise<void> {
    try {
      await requestReconnect();
      ui.notify("info", "正在重新连接守护进程");
      await waitUntilConnected(8_000);
    } catch (error) {
      ui.reportError(toDaemonError(error), "重连失败");
    }
  }

  return {
    status,
    sessionEpoch,
    subscriptionId,
    health,
    droppedEvents,
    isConnected,
    stateLabel,
    stateVariant,
    initialize,
    reconnect,
    addEventListener,
  };
});
