import { defineStore } from "pinia";
import { ref, watch } from "vue";

import {
  api,
  launchAtLoginEnabled,
  setLaunchAtLogin,
  type AutostartFailure,
} from "../api/client";
import { toDaemonError, type DaemonError } from "../api/errors";
import type { Settings } from "../api/generated";
import { useConnectionStore } from "./connection";
import { useUiStore } from "./ui";

/** Daemon-owned settings. The GUI keeps no authoritative copy. */
export const useSettingsStore = defineStore("settings", () => {
  const ui = useUiStore();
  const connection = useConnectionStore();

  const settings = ref<Settings | null>(null);
  const loading = ref(false);
  const saving = ref(false);
  const error = ref<DaemonError | null>(null);
  const loaded = ref(false);

  /**
   * Brings the OS login entry in line with the saved preference.
   *
   * The preference itself lives in the daemon; only the app knows its own path,
   * so the entry is written here. A failure never fails the save — the
   * preference is already stored — it is only reported when the user asked for
   * the change.
   */
  async function syncAutostart(enabled: boolean, report: boolean): Promise<void> {
    try {
      if ((await launchAtLoginEnabled()) === enabled) {
        return;
      }
      await setLaunchAtLogin(enabled);
    } catch (caught) {
      if (!report) {
        return;
      }
      const failure = caught as AutostartFailure;
      ui.notify(
        "error",
        failure.unsupported ? "这个平台还不支持登录自启动" : "登录自启动项未能写入",
        failure.message,
      );
    }
  }

  async function refresh(): Promise<void> {
    loading.value = true;
    try {
      const result = await api.getSettings();
      settings.value = result.settings;
      loaded.value = true;
      error.value = null;
      ui.setThemePreference(result.settings.theme);
      // Self-heals an entry that points at a path the app has moved away from.
      void syncAutostart(result.settings.launchDaemonAtLogin, false);
    } catch (caught) {
      error.value = toDaemonError(caught);
    } finally {
      loading.value = false;
    }
  }

  let loadFlight: Promise<void> | null = null;

  /**
   * Loads once. A caller arriving while a load is in flight waits for it
   * instead of returning early and reading `settings` while it is still null.
   */
  async function ensureLoaded(): Promise<void> {
    if (loaded.value) {
      return;
    }
    if (loadFlight === null) {
      loadFlight = refresh().finally(() => {
        loadFlight = null;
      });
    }
    await loadFlight;
  }

  /** Persists settings through the daemon and applies display effects locally. */
  async function save(next: Settings): Promise<Settings> {
    saving.value = true;
    try {
      const result = await api.updateSettings({ settings: next });
      settings.value = result.settings;
      ui.setThemePreference(result.settings.theme);
      await syncAutostart(result.settings.launchDaemonAtLogin, true);
      ui.notify("success", "设置已保存");
      return result.settings;
    } finally {
      saving.value = false;
    }
  }

  watch(
    () => connection.sessionEpoch,
    () => {
      void refresh();
    },
  );

  return { settings, loading, saving, error, loaded, refresh, ensureLoaded, save };
});
