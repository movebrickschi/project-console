/** Test double for `@tauri-apps/plugin-notification`. */

export interface SentNotification {
  title: string;
  body?: string;
}

const sent: SentNotification[] = [];

/** Every `sendNotification` call since the last reset, in order. */
export function sentNotifications(): readonly SentNotification[] {
  return sent;
}

export function resetNotifications(): void {
  sent.length = 0;
}

export async function isPermissionGranted(): Promise<boolean> {
  return true;
}

export async function requestPermission(): Promise<"granted"> {
  return "granted";
}

export function sendNotification(options: string | { title: string; body?: string }): void {
  if (typeof options === "string") {
    sent.push({ title: options });
    return;
  }
  sent.push({ title: options.title, ...(options.body === undefined ? {} : { body: options.body }) });
}
