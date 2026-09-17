/** Sanitizes a ZMODEM file name so it can be written under a picked directory. */

const WINDOWS_RESERVED = /^(con|prn|aux|nul|com[1-9]|lpt[1-9])(?:\.|$)/iu;
const UNSAFE = /[<>:"/\\|?*\u0000-\u001f]/gu;

/**
 * Turns a peer-supplied ZMODEM name into a single path segment.
 *
 * Absolute paths, `..`, reserved Windows device names, and control
 * characters are stripped so a download cannot escape the save folder.
 */
export function sanitizeTransferName(name: string): string {
  const base = name.replaceAll("\\", "/").split("/").pop()?.trim() ?? "";
  const cleaned = base.replace(UNSAFE, "_").replace(/[. ]+$/u, "");
  if (cleaned === "" || cleaned === "." || cleaned === ".." || WINDOWS_RESERVED.test(cleaned)) {
    return "download";
  }
  return cleaned;
}

/** Adds ` (n)` before the extension until `taken` no longer contains the name. */
export function uniquifyFileName(desired: string, taken: ReadonlySet<string>): string {
  if (!taken.has(desired)) {
    return desired;
  }
  const dot = desired.lastIndexOf(".");
  const stem = dot > 0 ? desired.slice(0, dot) : desired;
  const ext = dot > 0 ? desired.slice(dot) : "";
  for (let index = 1; index < 10_000; index += 1) {
    const candidate = `${stem} (${index})${ext}`;
    if (!taken.has(candidate)) {
      return candidate;
    }
  }
  return `${stem}-${Date.now()}${ext}`;
}
