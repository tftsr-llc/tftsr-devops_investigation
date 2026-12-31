import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";
import path from "path";

const host = process.env.TAURI_DEV_HOST;

// The web edition (`--mode web`) swaps Tauri's browser APIs for HTTP versions.
const tauriReplacements = {
  "@tauri-apps/api/core": "core",
  "@tauri-apps/api/event": "event",
  "@tauri-apps/plugin-dialog": "dialog",
  "@tauri-apps/plugin-clipboard-manager": "clipboard",
};

const webEntry = {
  name: "trcaa-web-entry",
  transformIndexHtml: {
    // Before Vite bundles the page, or the desktop entry is already baked in.
    order: "pre" as const,
    handler: (html: string) => html.replace("/src/main.tsx", "/src/web/main.ts"),
  },
};

export default defineConfig(async ({ mode }) => ({
  plugins: [react(), ...(mode === "web" ? [webEntry] : [])],
  build: mode === "web" ? { outDir: "dist-web" } : {},
  clearScreen: false,
  server: {
    port: 1420,
    strictPort: true,
    host: host || false,
    hmr: host
      ? { protocol: "ws", host, port: 1421 }
      : undefined,
    watch: { ignored: ["**/src-tauri/**"] },
  },
  resolve: {
    alias: {
      // Ahead of "@", which would otherwise claim it.
      ...(mode === "web"
        ? {
            "@/pages/Settings/Tiiny": path.resolve(__dirname, "./src/web/TiinyPage.tsx"),
            "@/lib/storeFile": path.resolve(__dirname, "./src/web/storeFile.ts"),
            "@/lib/fileDrop": path.resolve(__dirname, "./src/web/fileDrop.ts"),
          }
        : {}),
      "@": path.resolve(__dirname, "./src"),
      ...(mode === "web"
        ? Object.fromEntries(
            Object.entries(tauriReplacements).map(([from, to]) => [
              from,
              path.resolve(__dirname, `./src/web/${to}.ts`),
            ])
          )
        : {}),
    },
  },
  worker: {
    format: "es",
  },
  optimizeDeps: {
    include: [
      "ansi-to-react",
      "monaco-editor/esm/vs/language/json/json.worker",
      "monaco-editor/esm/vs/editor/editor.worker",
    ],
  },
}));
