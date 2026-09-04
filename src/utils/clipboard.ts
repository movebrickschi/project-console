import { readHostClipboardText } from "../api/clipboard";

/** Best-effort clipboard write for a desktop webview. */
export async function writeClipboard(text: string): Promise<boolean> {
  try {
    await navigator.clipboard.writeText(text);
    return true;
  } catch {
    return writeViaExecCommand(text);
  }
}

/**
 * Best-effort clipboard read; returns null when no text can be read.
 *
 * The host is asked first because the webview's own read is denied in the
 * packaged app. The browser API remains as the fallback for running the UI in
 * a plain browser during development.
 */
export async function readClipboard(): Promise<string | null> {
  const hosted = await readHostClipboardText();
  if (hosted !== null) {
    return hosted;
  }
  try {
    return await navigator.clipboard.readText();
  } catch {
    return null;
  }
}

function writeViaExecCommand(text: string): boolean {
  const element = document.createElement("textarea");
  element.value = text;
  element.setAttribute("readonly", "");
  element.style.position = "fixed";
  element.style.left = "-9999px";
  document.body.appendChild(element);
  element.select();
  try {
    return document.execCommand("copy");
  } catch {
    return false;
  } finally {
    element.remove();
  }
}
