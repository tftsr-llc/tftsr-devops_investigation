// Copyright (c) 2025 Shaun Arman
// MIT License - see LICENSE file for details

/**
 * Build-output guard: xterm's stylesheet must survive into the emitted bundle.
 *
 * ## Why this test exists, and what it can and cannot prove
 *
 * The whole reason the terminal bug took three rounds is that the existing
 * jsdom tests mock `@xterm/xterm` wholesale. They assert that `focus()` was
 * *called* and that `open()` was *invoked* on a `FakeTerminal`; no real xterm is
 * ever constructed, no glyph is ever painted, and jsdom has no layout engine, so
 * `getBoundingClientRect()` returns zeros for everything. A terminal that is
 * completely dead in a real WebView passes all of them.
 *
 * This is the one part of "does the terminal actually render?" that CAN be
 * checked offline and deterministically: whether xterm's CSS rules are present
 * in the CSS Vite actually emits. That matters because
 * `.xterm .xterm-helper-textarea` is what positions the keyboard-input textarea
 * off-screen, and `.xterm`/`.xterm-screen`/`.xterm-viewport` are what give the
 * rows a box. If a Vite CSS-ordering change, a Tailwind purge, or a dropped
 * `import "@xterm/xterm/css/xterm.css"` removed them, every terminal in the app
 * would break at once and no other test in the suite would notice.
 *
 * ## Honest limits
 *
 * This does NOT prove a terminal renders. It cannot prove:
 *   - that a glyph was painted (needs a real browser with a real font stack),
 *   - that the container had non-zero height at `open()` time (needs layout),
 *   - that a real keystroke reaches xterm's helper textarea (needs a real
 *     WebView; the failing platform is macOS WKWebView, which is not reachable
 *     from this Linux CI at all).
 * Those remain covered only by the on-screen diagnostics panel
 * (`components/terminal/TerminalDiagnostics`) reporting from the user's machine.
 *
 * The test SKIPS rather than fails when `dist/` is absent, so `npm run test:run`
 * on a fresh clone is not a false alarm; CI's frontend job builds before testing
 * and there is an explicit assertion below that a present `dist/` is complete.
 */

import { describe, it, expect } from "vitest";
import { readFileSync, existsSync, readdirSync } from "node:fs";
import { join, resolve } from "node:path";

const REPO_ROOT = resolve(__dirname, "../..");
const DIST_ASSETS = join(REPO_ROOT, "dist", "assets");

/**
 * Rules xterm needs for a terminal to be laid out and typable.
 *
 * `.xterm-rows` is deliberately NOT in this list: verified against
 * `node_modules/@xterm/xterm/css/xterm.css` (v6.0.0), that class has no CSS rule
 * at all — the renderer sets the row `width`/`height`/`line-height` inline from
 * measured character metrics. Asserting it would fail against a correct bundle.
 */
const REQUIRED_XTERM_SELECTORS = [
  ".xterm{",
  ".xterm-helper-textarea",
  ".xterm-screen",
  ".xterm-viewport",
  ".xterm-decoration-container",
];

function emittedCss(): string | null {
  if (!existsSync(DIST_ASSETS)) return null;
  const files = readdirSync(DIST_ASSETS).filter((f) => f.endsWith(".css"));
  if (files.length === 0) return null;
  return files.map((f) => readFileSync(join(DIST_ASSETS, f), "utf8")).join("\n");
}

const css = emittedCss();
const hasDist = css !== null;

describe.skipIf(!hasDist)("emitted bundle contains xterm's stylesheet", () => {
  it.each(REQUIRED_XTERM_SELECTORS)(
    "ships a rule for %s — without it no terminal in the app can render or take input",
    (selector) => {
      expect(css).toContain(selector);
    }
  );

  it("positions the helper textarea off-screen (the keyboard-input entry point)", () => {
    // The specific mechanism xterm relies on: the textarea must be pushed out of
    // view but remain focusable. `display:none` or a dropped rule would make it
    // unfocusable and the terminal silently deaf — precisely the reported class
    // of bug.
    const idx = css!.indexOf(".xterm-helper-textarea");
    expect(idx).toBeGreaterThan(-1);
    const end = css!.indexOf("}", idx);
    expect(end).toBeGreaterThan(idx);
    const rule = css!.slice(idx, end);
    expect(rule).toMatch(/left:\s*-9999em/);
    expect(rule).toMatch(/position:\s*absolute/);
    expect(rule).not.toMatch(/display:\s*none/);
  });

  it("gives .xterm a positioning context so absolutely-placed children land inside it", () => {
    const idx = css!.indexOf(".xterm{");
    expect(idx).toBeGreaterThan(-1);
    const end = css!.indexOf("}", idx);
    expect(end).toBeGreaterThan(idx);
    expect(css!.slice(idx, end)).toMatch(/position:\s*relative/);
  });
});

/**
 * A `dist/` that exists but carries no CSS at all would make every assertion
 * above vacuously skip. Fail loudly instead.
 */
describe("dist sanity", () => {
  it("has CSS in dist/assets whenever dist/assets exists", () => {
    if (!existsSync(DIST_ASSETS)) return; // not built; covered by the skip above
    const cssFiles = readdirSync(DIST_ASSETS).filter((f) => f.endsWith(".css"));
    expect(cssFiles.length).toBeGreaterThan(0);
  });
});
