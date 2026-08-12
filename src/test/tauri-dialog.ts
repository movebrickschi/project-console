/** Test double for `@tauri-apps/plugin-dialog`, wired through vitest aliases. */

export interface OpenOptions {
  directory?: boolean;
  multiple?: boolean;
  defaultPath?: string;
}

let nextResult: string | null = null;
let lastOptions: OpenOptions | null = null;

/** Sets what the next picker call returns. */
export function setDirectoryPickerResult(result: string | null): void {
  nextResult = result;
}

/** Returns the options passed to the last picker call. */
export function lastPickerOptions(): OpenOptions | null {
  return lastOptions;
}

export async function open(options: OpenOptions): Promise<string | null> {
  lastOptions = options;
  return nextResult;
}
