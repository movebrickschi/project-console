import {
  isPermissionGranted,
  requestPermission,
  sendNotification,
} from "@tauri-apps/plugin-notification";

import { isDesktopHost } from "./client";

const APP_TITLE = "项目控制台";

let permission: Promise<boolean> | null = null;

/**
 * Asks the OS once so the first successful run is not the one that pops a
 * permission prompt. Safe to call from the shell on mount.
 */
export function prepareDesktopNotifications(): Promise<boolean> {
  if (!isDesktopHost()) {
    return Promise.resolve(false);
  }
  permission ??= (async () => {
    if (await isPermissionGranted()) {
      return true;
    }
    return (await requestPermission()) === "granted";
  })().catch(() => false);
  return permission;
}

/**
 * Windows (and other desktop) toast at the screen corner. No-ops in the
 * browser, when permission is denied, or when the host plugin is missing.
 */
export async function notifyDesktop(body: string, title = APP_TITLE): Promise<void> {
  if (!(await prepareDesktopNotifications())) {
    return;
  }
  try {
    sendNotification({ title, body });
  } catch {
    // A missing or outdated sidecar should not break the in-app toast.
  }
}
