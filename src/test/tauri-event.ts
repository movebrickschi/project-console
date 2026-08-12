/** Test double for `@tauri-apps/api/event`, wired through vitest aliases. */

export type UnlistenFn = () => void;

type Listener = (event: { payload: unknown }) => void;

const listeners = new Map<string, Set<Listener>>();

export async function listen<T>(
  name: string,
  callback: (event: { payload: T }) => void,
): Promise<UnlistenFn> {
  const bucket = listeners.get(name) ?? new Set<Listener>();
  bucket.add(callback as Listener);
  listeners.set(name, bucket);
  return () => {
    bucket.delete(callback as Listener);
  };
}

/** Delivers one payload to every listener of `name`. */
export function emitHostEvent(name: string, payload: unknown): void {
  for (const listener of listeners.get(name) ?? []) {
    listener({ payload });
  }
}

/** Clears listeners between tests. */
export function resetHostEvents(): void {
  listeners.clear();
}
