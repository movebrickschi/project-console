/** Test double for `@tauri-apps/plugin-dialog`, wired through vitest aliases. */

let nextResult: string | null = null;

/** Sets what the next picker call returns. */
export function setDirectoryPickerResult(result: string | null): void {
  nextResult = result;
}

export async function open(): Promise<string | null> {
  return nextResult;
}
