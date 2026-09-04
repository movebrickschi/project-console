/** Test double for `@tauri-apps/plugin-clipboard-manager`, wired through vitest aliases. */

let text: string | null = null;

/** Sets what the host clipboard holds; `null` makes a read fail as it does when the clipboard has no text. */
export function setClipboardText(next: string | null): void {
  text = next;
}

export async function readText(): Promise<string> {
  if (text === null) {
    throw new Error("clipboard holds no text");
  }
  return text;
}
