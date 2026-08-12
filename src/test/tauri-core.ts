/** Test double for `@tauri-apps/api/core`, wired through vitest aliases. */

export type InvokeHandler = (
  command: string,
  args: Record<string, unknown>,
) => unknown | Promise<unknown>;

let handler: InvokeHandler = (command) => {
  throw new Error(`no invoke handler installed for ${command}`);
};

/** Installs the fake desktop host used by a test. */
export function setInvokeHandler(next: InvokeHandler): void {
  handler = next;
}

export async function invoke<T>(
  command: string,
  args: Record<string, unknown> = {},
): Promise<T> {
  return (await handler(command, args)) as T;
}
