import { defineStore } from "pinia";
import { ref } from "vue";

import { notifyDesktop } from "../api/desktopNotification";
import { applyWindowTheme } from "../api/desktopWindow";
import type { DaemonError } from "../api/errors";
import type { ThemePreference } from "../api/generated";

export type ToastKind = "error" | "success" | "info";

export interface Toast {
  id: number;
  kind: ToastKind;
  message: string;
  detail?: string;
}

const TOAST_TIMEOUT_MS = 3_000;
const MAX_TOASTS = 4;

type ResolvedTheme = "light" | "dark";

/** Global, view-independent feedback and theme application. */
export const useUiStore = defineStore("ui", () => {
  const toasts = ref<Toast[]>([]);
  const preference = ref<ThemePreference>("system");
  const resolvedTheme = ref<ResolvedTheme>("light");

  let nextToastId = 1;
  let systemQuery: MediaQueryList | null = null;

  function dismiss(id: number): void {
    toasts.value = toasts.value.filter((toast) => toast.id !== id);
  }

  function notify(kind: ToastKind, message: string, detail?: string): number {
    const id = nextToastId;
    nextToastId += 1;
    const toast: Toast = { id, kind, message, ...(detail === undefined ? {} : { detail }) };
    toasts.value = [...toasts.value, toast].slice(-MAX_TOASTS);
    window.setTimeout(() => dismiss(id), TOAST_TIMEOUT_MS);
    return id;
  }

  /** Surfaces a daemon failure without losing its diagnostic detail. */
  function reportError(error: DaemonError, context?: string): void {
    const message = context === undefined ? error.message : `${context}：${error.message}`;
    notify("error", message, `错误码 ${error.code}`);
  }

  /**
   * In-app toast plus an OS toast. The OS toast is what shows at the screen
   * corner when the window is hidden, unfocused, or sitting in the tray.
   */
  function announceSuccess(message: string, detail?: string): void {
    notify("success", message, detail);
    void notifyDesktop(detail === undefined ? message : `${message} · ${detail}`);
  }

  function announceFailure(message: string, detail?: string): void {
    notify("error", message, detail);
    void notifyDesktop(detail === undefined ? message : `${message} · ${detail}`);
  }

  function applyResolvedTheme(theme: ResolvedTheme): void {
    resolvedTheme.value = theme;
    document.documentElement.dataset["theme"] = theme;
    // Native <select> option popups follow color-scheme, not our CSS tokens.
    document.documentElement.style.colorScheme = theme;
    void applyWindowTheme(theme);
  }

  function systemTheme(): ResolvedTheme {
    return systemQuery?.matches === true ? "dark" : "light";
  }

  function resolve(): void {
    applyResolvedTheme(preference.value === "system" ? systemTheme() : preference.value);
  }

  /** Applies a theme preference and keeps following the OS while set to system. */
  function setThemePreference(next: ThemePreference): void {
    preference.value = next;
    if (systemQuery === null && typeof window.matchMedia === "function") {
      systemQuery = window.matchMedia("(prefers-color-scheme: dark)");
      systemQuery.addEventListener("change", () => {
        if (preference.value === "system") {
          resolve();
        }
      });
    }
    resolve();
  }

  return {
    toasts,
    preference,
    resolvedTheme,
    notify,
    announceSuccess,
    announceFailure,
    reportError,
    dismiss,
    setThemePreference,
  };
});
