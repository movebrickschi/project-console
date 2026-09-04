import { fileURLToPath } from "node:url";

import vue from "@vitejs/plugin-vue";
import { defineConfig } from "vitest/config";

/** The Tauri host is replaced by local doubles so views can run headless. */
export default defineConfig({
  plugins: [vue()],
  define: {
    __APP_VERSION__: JSON.stringify("0.1.0-test"),
  },
  resolve: {
    alias: [
      {
        find: "@tauri-apps/api/core",
        replacement: fileURLToPath(new URL("./src/test/tauri-core.ts", import.meta.url)),
      },
      {
        find: "@tauri-apps/api/event",
        replacement: fileURLToPath(new URL("./src/test/tauri-event.ts", import.meta.url)),
      },
      {
        find: "@tauri-apps/api/window",
        replacement: fileURLToPath(new URL("./src/test/tauri-window.ts", import.meta.url)),
      },
      {
        find: "@tauri-apps/plugin-clipboard-manager",
        replacement: fileURLToPath(new URL("./src/test/tauri-clipboard.ts", import.meta.url)),
      },
      {
        find: "@tauri-apps/plugin-dialog",
        replacement: fileURLToPath(new URL("./src/test/tauri-dialog.ts", import.meta.url)),
      },
      {
        find: "@tauri-apps/plugin-opener",
        replacement: fileURLToPath(new URL("./src/test/tauri-opener.ts", import.meta.url)),
      },
      {
        find: "@tauri-apps/plugin-notification",
        replacement: fileURLToPath(new URL("./src/test/tauri-notification.ts", import.meta.url)),
      },
    ],
  },
  test: {
    environment: "happy-dom",
    include: ["src/**/*.test.ts"],
    setupFiles: [fileURLToPath(new URL("./src/test/setup.ts", import.meta.url))],
    restoreMocks: true,
  },
});
