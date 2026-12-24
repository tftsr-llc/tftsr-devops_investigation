import { defineConfig } from "vitest/config";
import react from "@vitejs/plugin-react";
import path from "path";

export default defineConfig({
  plugins: [react()],
  test: {
    globals: true,
    environment: "jsdom",
    environmentOptions: {
      jsdom: {
        url: "http://localhost",
      },
    },
    include: ["tests/unit/**/*.{test,spec}.{ts,tsx}"],
    exclude: ["tests/e2e/**"],
    // Vitest's defaults are testTimeout 5000ms / hookTimeout 10000ms. The 5s test budget
    // is too tight for this suite on CI: the runners are shared k3s pods with a 2Gi dind
    // container and no CPU reservation, so heavy React render tests slow down by several
    // multiples under load. Two CI failures on PRs that touched no application code proved
    // it: ERDiagram "renders without requiring a React Flow provider" failed at 5228ms
    // (i.e. 228ms over budget), and proxmoxSelectionPersistence "keeps the cluster selected
    // on VMsPage when CephPage mounts afterwards" exceeded 5000ms despite running in ~700ms
    // on an unloaded machine — roughly a 7x slowdown. Fixing those tests one at a time is
    // whack-a-mole; the missing global budget is the actual defect.
    //
    // 20000ms is ~4x the worst observed CI duration (5228ms) and ~1.5x the slowest plausible
    // load spike, so genuine load no longer produces red builds, while a test that is truly
    // hung (deadlocked promise, never-resolving waitFor) still fails — just 20s later instead
    // of 5s, which is negligible against a multi-minute job. Much larger values (60s+) would
    // let a single hang burn a scarce CI job slot for no diagnostic gain.
    //
    // hookTimeout is raised to match rather than left at its 10000ms default: setup/teardown
    // hooks run on the same loaded runners and have the same exposure, and a single budget is
    // easier to reason about than two. Per-test/per-hook overrides still win over these values
    // (vitest resolves `timeout ?? default`), so an intentional narrower or wider choice on an
    // individual test — e.g. the 20000ms override on the Proxmox test — is unaffected.
    testTimeout: 20000,
    hookTimeout: 20000,
    setupFiles: ["./tests/unit/setup.ts"],
    coverage: {
      provider: "v8",
      reporter: ["text", "json", "html"],
      include: ["src/**/*.{ts,tsx}"],
      exclude: ["src/main.tsx"],
    },
  },
  resolve: {
    alias: {
      "@": path.resolve(__dirname, "./src"),
      // monaco-editor's package.json exposes only a "module" field and no
      // "exports"/"main", so Vite's SSR/node resolver used by Vitest cannot
      // resolve the bare specifier and any test that transitively imports
      // MonacoSQLEditor fails with "Failed to resolve import monaco-editor".
      // Point the bare specifier at the real ESM entry so App-level render
      // tests (which pull in the Database pages) can load.
      "monaco-editor": path.resolve(
        __dirname,
        "./node_modules/monaco-editor/esm/vs/editor/editor.api.js"
      ),
    },
  },
});
