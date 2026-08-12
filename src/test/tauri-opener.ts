/** Test double for `@tauri-apps/plugin-opener`, wired through vitest aliases. */

let opened: string[] = [];

/** Returns every URL handed to the system browser, in order. */
export function openedUrls(): string[] {
  return [...opened];
}

export function resetOpenedUrls(): void {
  opened = [];
}

export async function openUrl(url: string): Promise<void> {
  opened.push(url);
}
