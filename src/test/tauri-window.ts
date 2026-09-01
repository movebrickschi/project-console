/** Test double for `@tauri-apps/api/window`, wired through vitest aliases. */

export type WindowCall =
  | "minimize"
  | "toggleMaximize"
  | "close"
  | "hide"
  | "isMaximized"
  | "startDragging"
  | `setTheme:${string}`;

const calls: WindowCall[] = [];
let maximized = false;

/** Every window command since the last reset, in order. */
export function windowCalls(): readonly WindowCall[] {
  return calls;
}

export function resetWindow(): void {
  calls.length = 0;
  maximized = false;
}

export function getCurrentWindow() {
  return {
    label: "main",
    minimize: async () => {
      calls.push("minimize");
    },
    toggleMaximize: async () => {
      calls.push("toggleMaximize");
      maximized = !maximized;
    },
    close: async () => {
      calls.push("close");
    },
    hide: async () => {
      calls.push("hide");
    },
    isMaximized: async () => {
      calls.push("isMaximized");
      return maximized;
    },
    startDragging: async () => {
      calls.push("startDragging");
    },
    setTheme: async (theme: "light" | "dark" | null) => {
      calls.push(`setTheme:${theme ?? "system"}`);
    },
    onResized: async () => () => undefined,
  };
}
