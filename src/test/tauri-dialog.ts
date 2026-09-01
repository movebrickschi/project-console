/** Test double for `@tauri-apps/plugin-dialog`, wired through vitest aliases. */

let nextOpenResult: string | string[] | null = null;
let nextSaveResult: string | null = null;

/** Sets what the next `open` picker call returns（旧名，目录选择测试沿用）. */
export function setDirectoryPickerResult(result: string | null): void {
  nextOpenResult = result;
}

/** Sets what the next `open` picker call returns（支持多选返回数组）. */
export function setOpenDialogResult(result: string | string[] | null): void {
  nextOpenResult = result;
}

/** Sets what the next `save` picker call returns. */
export function setSaveDialogResult(result: string | null): void {
  nextSaveResult = result;
}

export async function open(): Promise<string | string[] | null> {
  return nextOpenResult;
}

export async function save(): Promise<string | null> {
  return nextSaveResult;
}
