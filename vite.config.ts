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
  },
  build: {
    target: "es2022",
    sourcemap: true,
  },
});
