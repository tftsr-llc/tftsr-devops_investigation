// Copyright (c) 2025 Shaun Arman
// MIT License - see LICENSE file for details

/**
 * Structural guard: the whole app must be on ONE xterm major, the maintained
 * scoped packages (`@xterm/*`).
 *
 * `xterm@5.3.0` is deprecated upstream ("This package is now deprecated. Move
 * to @xterm/xterm instead") and `npm ci` printed that warning on every install.
 * The repo carried BOTH majors: five components on the legacy `xterm` /
 * `xterm-addon-fit` / `xterm-addon-web-links` specifiers, while
 * `Proxmox/XtermConsole` already used `@xterm/xterm` + `@xterm/addon-fit`.
 * Two xterm majors in one bundle means two copies of the renderer, two
 * independent module registries (so `vi.mock("xterm")` silently fails to
 * intercept a component that imports `@xterm/xterm`), and divergent behaviour
 * between terminals.
 *
 * These assertions read the real source and the real package.json rather than
 * mocking anything, so a new component that reaches for the deprecated
 * specifier fails here instead of shipping.
 */

import { describe, it, expect } from "vitest";
import { readFileSync, readdirSync, statSync } from "node:fs";
import { join, resolve } from "node:path";

const REPO_ROOT = resolve(__dirname, "../..");
const SRC = join(REPO_ROOT, "src");

function walk(dir: string): string[] {
  return readdirSync(dir).flatMap((entry) => {
    const full = join(dir, entry);
    if (statSync(full).isDirectory()) return walk(full);
    return /\.(ts|tsx)$/.test(entry) ? [full] : [];
  });
}

const sourceFiles = walk(SRC);

/** `from "xterm"` / `from 'xterm-addon-fit'` etc — NOT `@xterm/...`. */
const LEGACY_IMPORT = /from\s+["'](xterm|xterm-addon-fit|xterm-addon-web-links)(\/[^"']*)?["']/;

describe("xterm package hygiene — one major, no deprecated packages", () => {
  it("no source file imports the deprecated legacy xterm specifiers", () => {
    const offenders = sourceFiles
      .filter((f) => LEGACY_IMPORT.test(readFileSync(f, "utf8")))
      .map((f) => f.slice(REPO_ROOT.length + 1));

    expect(offenders).toEqual([]);
  });

  it("every component that constructs a Terminal imports it from @xterm/xterm", () => {
    const constructors = sourceFiles.filter((f) => {
      const src = readFileSync(f, "utf8");
      return /new\s+(XTerminal|Terminal)\s*\(/.test(src) && /from\s+["']@?xterm/.test(src);
    });

    // Sanity: the sweep must actually find the terminal components, otherwise
    // this test would pass vacuously on an empty list.
    expect(constructors.length).toBeGreaterThanOrEqual(6);

    for (const file of constructors) {
      const src = readFileSync(file, "utf8");
      expect(src, `${file} must import Terminal from @xterm/xterm`).toMatch(
        /from\s+["']@xterm\/xterm["']/
      );
    }
  });

  it("package.json declares only the scoped @xterm packages", () => {
    const pkg = JSON.parse(readFileSync(join(REPO_ROOT, "package.json"), "utf8")) as {
      dependencies?: Record<string, string>;
      devDependencies?: Record<string, string>;
    };
    const all = { ...pkg.dependencies, ...pkg.devDependencies };

    expect(Object.keys(all)).not.toContain("xterm");
    expect(Object.keys(all)).not.toContain("xterm-addon-fit");
    expect(Object.keys(all)).not.toContain("xterm-addon-web-links");

    expect(Object.keys(all)).toContain("@xterm/xterm");
    expect(Object.keys(all)).toContain("@xterm/addon-fit");
    expect(Object.keys(all)).toContain("@xterm/addon-web-links");
  });

  it("xterm's stylesheet is imported from the scoped package, never the legacy path", () => {
    const cssImporters = sourceFiles.filter((f) => readFileSync(f, "utf8").includes("xterm.css"));
    expect(cssImporters.length).toBeGreaterThan(0);

    for (const file of cssImporters) {
      const src = readFileSync(file, "utf8");
      expect(src, `${file} must use the @xterm/xterm css path`).toMatch(
        /@xterm\/xterm\/css\/xterm\.css/
      );
      expect(src, `${file} must not use the legacy css path`).not.toMatch(
        /["']xterm\/css\/xterm\.css["']/
      );
    }
  });
});
