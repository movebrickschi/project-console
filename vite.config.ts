import { readFileSync } from "node:fs";

import { defineConfig } from "vite";
import vue from "@vitejs/plugin-vue";

const manifest = JSON.parse(
  readFileSync(new URL("./package.json", import.meta.url), "utf8"),
) as { version: string };

export default defineConfig({
  plugins: [vue()],
  clearScreen: false,
  define: {
    __APP_VERSION__: JSON.stringify(manifest.version),
  },
  server: {
    host: "127.0.0.1",
    // Not Tauri's default 1420: this console runs other projects' dev servers,
    // and those commonly hold that port themselves.
    port: 17420,
    strictPort: true,
    watch: {
      // Agent/tool scratch under `.tmp` must not full-reload the WebView (seen as
      // the desktop "auto-closing"). Same for local tauri:dev capture logs.
      ignored: ["**/.tmp/**", "**/tauri-dev-restart*.log", "**/*.err.log"],
    },
  },
  build: {
    target: "es2022",
    // Only `vite build` reads this; the dev server keeps its own maps either
    // way. The binary embeds all of `dist` and release builds ship no devtools
    // to read a map with, so shipping them only inflates the exe.
    sourcemap: false,
  },
});

