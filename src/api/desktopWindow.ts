import { getCurrentWindow } from "@tauri-apps/api/window";

import { isDesktopHost } from "./client";

type DesktopWindow = ReturnType<typeof getCurrentWindow>;

function currentWindow(): DesktopWindow | null {
  if (!isDesktopHost()) {
    return null;
  }
  return getCurrentWindow();
}

/** Paints the native chrome to match the resolved light/dark theme. */
export async function applyWindowTheme(theme: "light" | "dark"): Promise<void> {
  const window = currentWindow();
  if (window === null) {
    return;
  }
  try {
    await window.setTheme(theme);
  } catch {
    // Theme sync is cosmetic; a missing permission must not block the UI.
  }
}

export async function minimizeWindow(): Promise<void> {
  await currentWindow()?.minimize();
}

export async function toggleMaximizeWindow(): Promise<void> {
  await currentWindow()?.toggleMaximize();
}

export async function closeWindow(): Promise<void> {
  const window = currentWindow();
  if (window === null) {
    return;
  }
  try {
    await window.close();
  } catch {
    // Tray-hosted windows treat close as hide; if the close command is
    // refused, hiding still gets the window out of the way.
    await window.hide();
  }
}

export async function isWindowMaximized(): Promise<boolean> {
  const window = currentWindow();
  if (window === null) {
    return false;
  }
  try {
    return await window.isMaximized();
  } catch {
    return false;
  }
}

export async function onWindowResized(handler: () => void): Promise<() => void> {
  const window = currentWindow();
  if (window === null) {
    return () => undefined;
  }
  try {
    return await window.onResized(() => {
      handler();
    });
  } catch {
    return () => undefined;
  }
}
