// Copyright (c) 2025 Shaun Arman
// MIT License - see LICENSE file for details

/**
 * Guard: the terminal must re-fit when its CONTAINER resizes, not only when the
 * window does.
 *
 * ## The demonstrated defect
 *
 * `LocalTerminalView` called `fitAddon.fit()` once immediately after `open()`
 * and thereafter only from a `window.addEventListener("resize", …)` handler.
 * That misses every container-only resize: the diagnostics panel expanding or
 * collapsing, the bottom dock opening, the sidebar collapsing, or a `flex-1`
 * sibling changing size — none of which fire a window `resize` event.
 *
 * Measured in a real browser against the PRODUCTION build: shrinking the
 * container from 303px to 150px left xterm's own `.xterm-screen` at 300px —
 * still laid out for the size the box had at `open()` time — and calling
 * `fit()` by hand then corrected it to 150px. Since the surface is
 * `overflow-hidden`, the excess is not scrolled to, it is simply invisible: a
 * terminal that looks truncated at the bottom, potentially hiding the prompt.
 *
 * ## Honest limits
 *
 * These guards prove the ResizeObserver is CREATED, observes the container,
 * calls `fit()` when notified, and is disconnected on unmount. They do NOT
 * prove the browser delivers the notification: the headless Chromium available
 * here reports `document.visibilityState === "hidden"` and never fires
 * `requestAnimationFrame` or `ResizeObserver` callbacks at all (verified with a
 * plain 100px→400px div resize: 0 callbacks). So this is a defensible
 * correctness fix for a real, measured gap — not a demonstrated fix for the
 * reported keyboard-input bug.
 *
 * A ResizeObserver is the only mechanism that catches container-only changes,
 * which is why it is asserted structurally here rather than by measuring (jsdom
 * has no layout engine and no real ResizeObserver behaviour either).
 */

import { describe, it, expect, vi, beforeEach } from "vitest";
import { render, waitFor } from "@testing-library/react";

vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn(() => Promise.resolve(() => {})),
}));

vi.mock("@/lib/tauriCommands", () => ({
  startLocalTerminalSessionCmd: vi.fn().mockResolvedValue("sid"),
  sendPtyStdinCmd: vi.fn().mockResolvedValue(undefined),
  resizePtySessionCmd: vi.fn().mockResolvedValue(undefined),
  terminatePtySessionCmd: vi.fn().mockResolvedValue(undefined),
}));

const fitSpy = vi.fn();

vi.mock("@xterm/xterm", () => ({
  Terminal: class {
    onData = vi.fn(() => ({ dispose: vi.fn() }));
    onResize = vi.fn(() => ({ dispose: vi.fn() }));
    open = vi.fn();
    write = vi.fn();
    reset = vi.fn();
    dispose = vi.fn();
    loadAddon = vi.fn();
    focus = vi.fn();
  },
}));
vi.mock("@xterm/addon-fit", () => ({
  FitAddon: class {
    fit = fitSpy;
    dispose = vi.fn();
  },
}));
vi.mock("@xterm/addon-web-links", () => ({
  WebLinksAddon: class {
    dispose = vi.fn();
  },
}));

import { LocalTerminalView } from "@/components/terminal/LocalTerminalView";

/** Captures the ResizeObserver instances the component creates. */
interface FakeRO {
  callback: ResizeObserverCallback;
  observed: Element[];
  disconnected: boolean;
}
let observers: FakeRO[] = [];

beforeEach(() => {
  vi.clearAllMocks();
  observers = [];
  // jsdom has no ResizeObserver at all, so the component would throw without a
  // stand-in — itself proof the production code needs the guard below.
  (globalThis as unknown as { ResizeObserver: unknown }).ResizeObserver = class {
    private self: FakeRO;
    constructor(cb: ResizeObserverCallback) {
      this.self = { callback: cb, observed: [], disconnected: false };
      observers.push(this.self);
    }
    observe(el: Element) {
      this.self.observed.push(el);
    }
    unobserve() {}
    disconnect() {
      this.self.disconnected = true;
    }
  };
});

describe("terminal re-fits on container resize", () => {
  it("observes the terminal container with a ResizeObserver", async () => {
    const { getByTestId } = render(<LocalTerminalView isWindows={false} />);
    await waitFor(() => expect(observers.length).toBeGreaterThan(0));

    const surface = getByTestId("local-terminal-surface");
    const watching = observers.some((o) => o.observed.includes(surface));
    expect(watching).toBe(true);
  });

  it("re-fits when the observer reports a container size change", async () => {
    render(<LocalTerminalView isWindows={false} />);
    await waitFor(() => expect(observers.length).toBeGreaterThan(0));

    fitSpy.mockClear();
    observers[0]!.callback([], {} as ResizeObserver);

    expect(fitSpy).toHaveBeenCalled();
  });

  it("disconnects the observer on unmount so a disposed terminal is never re-fit", async () => {
    const { unmount } = render(<LocalTerminalView isWindows={false} />);
    await waitFor(() => expect(observers.length).toBeGreaterThan(0));

    unmount();

    expect(observers.every((o) => o.disconnected)).toBe(true);
  });

  it("survives a browser with no ResizeObserver at all", async () => {
    // Assigning undefined rather than `delete`: the global is non-configurable
    // in this environment, and `typeof x !== "undefined"` — the check the
    // component uses — treats both identically.
    (globalThis as unknown as { ResizeObserver: unknown }).ResizeObserver = undefined;
    // Must not throw: an older WebView without ResizeObserver should still get a
    // working (if non-re-fitting) terminal rather than a crashed page.
    expect(() => render(<LocalTerminalView isWindows={false} />)).not.toThrow();
  });
});
