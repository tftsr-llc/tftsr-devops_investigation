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
 * specifier fails here instead of shipping. The sweep covers `src/`, `tests/`
 * AND `scripts/`: a legacy specifier inside a `vi.mock(...)` is the worst case
 * of all, because the mock then silently fails to intercept and the suite passes
 * while testing nothing.
 */

import { describe, it, expect } from "vitest";
import { readFileSync, readdirSync, statSync, existsSync } from "node:fs";
import { join, resolve } from "node:path";

const REPO_ROOT = resolve(__dirname, "../..");
const SRC = join(REPO_ROOT, "src");
const TESTS = join(REPO_ROOT, "tests");
const SCRIPTS = join(REPO_ROOT, "scripts");

function walk(dir: string): string[] {
  return readdirSync(dir).flatMap((entry) => {
    const full = join(dir, entry);
    if (statSync(full).isDirectory()) return walk(full);
    return /\.(ts|tsx)$/.test(entry) ? [full] : [];
  });
}

const sourceFiles = walk(SRC);

/**
 * Every hand-written TS/TSX file in the repo, not just `src/`.
 *
 * The sweep originally covered `src/` alone, which left the single most
 * dangerous reintroduction path unguarded: a **test mock**. A `vi.mock` is keyed
 * on the exact module specifier, so `vi.mock("xterm")` against a component that
 * imports `@xterm/xterm` does not intercept anything — the mock silently stops
 * applying and the suite passes while testing nothing (real jsdom xterm blowing
 * up, or worse, quietly succeeding). Legacy specifiers in `tests/` are therefore
 * exactly as much of a hygiene violation as legacy specifiers in `src/`, and
 * `scripts/` is swept for the same reason.
 */
const allProjectFiles = [SRC, TESTS, SCRIPTS]
  .filter((dir) => existsSync(dir))
  .flatMap((dir) => walk(dir));

/**
 * Legacy (deprecated, unscoped) xterm specifiers in every import form the
 * codebase can express them:
 *   - `from "xterm"` / `from 'xterm-addon-fit'`
 *   - `import "xterm/css/xterm.css"` (side-effect import, no `from`)
 *   - `import("xterm")` (dynamic import — the form `React.lazy` uses)
 *   - `require("xterm-addon-web-links")`
 *   - `vi.mock("xterm")` / `jest.mock('xterm-addon-fit')`
 *
 * All must NOT match the scoped `@xterm/...` packages, hence the `["']`
 * immediately before `xterm` with no `@`.
 */
const LEGACY_PKG = String.raw`(xterm|xterm-addon-fit|xterm-addon-web-links)(\/[^"']*)?`;
const LEGACY_IMPORT = new RegExp(
  String.raw`(?:from\s*|\bimport\s*\(\s*|\brequire\s*\(\s*|\b(?:vi|jest)\.mock\s*\(\s*|\bimport\s+)["']${LEGACY_PKG}["']`
);

/**
 * This very file is the one legitimate place a legacy specifier may appear as a
 * literal (the pattern above, and the documented examples in the comments), so
 * it is excluded from its own sweep. The regex is instead validated directly by
 * the "recognises every import form" case below, which is what keeps the
 * exclusion from becoming a hole.
 */
const SELF = resolve(__filename);
const sweptFiles = allProjectFiles.filter((f) => resolve(f) !== SELF);

describe("xterm package hygiene — one major, no deprecated packages", () => {
  it("no source, test, or script file imports the deprecated legacy xterm specifiers", () => {
    // Sanity: the sweep must actually be looking at files, and specifically at
    // more than `src/` — otherwise a narrowed sweep would pass vacuously.
    expect(sweptFiles.length).toBeGreaterThan(sourceFiles.length);
    expect(
      sweptFiles.some((f) => f.startsWith(TESTS)),
      "the sweep must cover tests/ — a legacy specifier in a vi.mock silently stops intercepting"
    ).toBe(true);

    const offenders = sweptFiles
      .filter((f) => LEGACY_IMPORT.test(readFileSync(f, "utf8")))
      .map((f) => f.slice(REPO_ROOT.length + 1));

    expect(offenders).toEqual([]);
  });

  it("recognises every import form a legacy specifier can be reintroduced through", () => {
    // Direct proof the pattern above has teeth, independent of whether any file
    // in the repo currently violates it. Each string is a real reintroduction
    // path; a regex that misses any of them is a hole in the sweep.
    const mustMatch = [
      'import { Terminal } from "xterm";',
      "import { FitAddon } from 'xterm-addon-fit';",
      'import "xterm/css/xterm.css";',
      'const { Terminal } = await import("xterm");',
      "const mod = await import('xterm-addon-web-links');",
      'const { Terminal } = require("xterm");',
      'vi.mock("xterm", () => ({ Terminal: class {} }));',
      "jest.mock('xterm-addon-fit');",
      'export { Terminal } from "xterm";',
    ];
    for (const line of mustMatch) {
      expect(LEGACY_IMPORT.test(line), `must flag: ${line}`).toBe(true);
    }

    // ...and must NOT fire on the scoped packages the repo is supposed to use,
    // or the guard would be unsatisfiable and get deleted by the next dev.
    const mustNotMatch = [
      'import { Terminal } from "@xterm/xterm";',
      "import { FitAddon } from '@xterm/addon-fit';",
      'import "@xterm/xterm/css/xterm.css";',
      'vi.mock("@xterm/xterm", () => ({ Terminal: class {} }));',
      'const m = await import("@xterm/addon-web-links");',
    ];
    for (const line of mustNotMatch) {
      expect(LEGACY_IMPORT.test(line), `must NOT flag: ${line}`).toBe(false);
    }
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
    // Swept repo-wide (minus this file) so a test that mocks the stylesheet
    // module by its legacy path is caught too.
    const cssImporters = sweptFiles.filter((f) => readFileSync(f, "utf8").includes("xterm.css"));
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
