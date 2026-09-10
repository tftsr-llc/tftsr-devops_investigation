// Copyright (c) 2025 Shaun Arman
// MIT License - see LICENSE file for details

/**
 * Structural guard on the terminal page's height chain.
 *
 * ## Why structural and not a rect assertion
 *
 * xterm renders nothing usable if its container has zero height at `open()`
 * time, and `FitAddon.fit()` on a 0-height parent computes degenerate rows/cols
 * — a terminal that looks dead. The obvious test ("assert the surface has
 * non-zero height") is impossible here: **jsdom has no layout engine**, so
 * `getBoundingClientRect()` returns all zeros for every element regardless of
 * whether the CSS is correct or catastrophically broken. Such a test would be
 * either always-failing or asserting nothing.
 *
 * What CAN be pinned offline is the chain of classes that a full-height flex
 * child depends on. Tailwind's `flex-1` only fills its parent if every flex
 * ancestor also has `min-h-0` (otherwise the child's content-based min-height
 * wins and the box either overflows or collapses), and the routed page must
 * itself be `h-full`. This exact class of mistake already caused one shipped
 * terminal bug in this repo (the `h-screen` sibling / `<BottomPanel/>` incident),
 * which is why it is worth pinning even indirectly.
 *
 * ## Honest limits
 *
 * This does not prove the terminal renders. It proves the classes that make a
 * full-height terminal possible are still present, so a refactor cannot silently
 * remove them. The measured-in-a-real-browser evidence for the production build
 * of this page is recorded in the PR; live evidence from the user's own machine
 * comes from `components/terminal/TerminalDiagnostics`.
 */

import { describe, it, expect, vi } from "vitest";
import { render, screen } from "@testing-library/react";

vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn(() => Promise.resolve(() => {})),
}));

vi.mock("@/lib/tauriCommands", () => ({
  startLocalTerminalSessionCmd: vi.fn().mockResolvedValue("sid"),
  sendPtyStdinCmd: vi.fn().mockResolvedValue(undefined),
  resizePtySessionCmd: vi.fn().mockResolvedValue(undefined),
  terminatePtySessionCmd: vi.fn().mockResolvedValue(undefined),
}));

vi.mock("@xterm/xterm", () => {
  class FakeTerminal {
    onData = vi.fn(() => ({ dispose: vi.fn() }));
    onResize = vi.fn(() => ({ dispose: vi.fn() }));
    open = vi.fn();
    write = vi.fn();
    reset = vi.fn();
    dispose = vi.fn();
    loadAddon = vi.fn();
    focus = vi.fn();
  }
  return { Terminal: FakeTerminal };
});
vi.mock("@xterm/addon-fit", () => ({
  FitAddon: class {
    fit = vi.fn();
    dispose = vi.fn();
  },
}));
vi.mock("@xterm/addon-web-links", () => ({
  WebLinksAddon: class {
    dispose = vi.fn();
  },
}));

import { TerminalPage } from "@/pages/Terminal/TerminalPage";

const classesOf = (el: HTMLElement) => (el.getAttribute("class") ?? "").split(/\s+/);

describe("terminal page height chain", () => {
  it("makes the page fill its routed slot", () => {
    render(<TerminalPage />);
    const page = screen.getByTestId("terminal-page");
    expect(classesOf(page)).toContain("h-full");
    // Without min-h-0 the header + terminal content set a min-height that
    // overflows the slot instead of letting the terminal shrink into it.
    expect(classesOf(page)).toContain("min-h-0");
    expect(classesOf(page)).toContain("flex-col");
  });

  it("gives the terminal wrapper flex-1 AND min-h-0 — both are required", () => {
    render(<TerminalPage />);
    const view = screen.getByTestId("local-terminal-view");
    const wrapper = view.parentElement!;
    const cls = classesOf(wrapper as HTMLElement);
    expect(cls).toContain("flex-1");
    expect(cls).toContain("min-h-0");
  });

  it("keeps min-h-0 on every flex ancestor between the page and the xterm surface", () => {
    render(<TerminalPage />);
    const surface = screen.getByTestId("local-terminal-surface");
    const page = screen.getByTestId("terminal-page");

    // Walk up from the surface to the page; every intermediate element that
    // participates in the height chain must carry min-h-0, or the surface's
    // flex-1 resolves against a content-sized (not slot-sized) parent.
    let node: HTMLElement | null = surface.parentElement;
    const offenders: string[] = [];
    while (node && node !== page.parentElement) {
      const cls = classesOf(node);
      const isFlexChainMember = cls.includes("flex-1") || cls.includes("flex");
      if (isFlexChainMember && !cls.includes("min-h-0")) {
        offenders.push(node.getAttribute("data-testid") ?? cls.join(" "));
      }
      node = node.parentElement;
    }
    expect(offenders).toEqual([]);
  });

  it("keeps the xterm surface itself on flex-1 min-h-0", () => {
    render(<TerminalPage />);
    const cls = classesOf(screen.getByTestId("local-terminal-surface"));
    expect(cls).toContain("flex-1");
    expect(cls).toContain("min-h-0");
  });

  // The header must NOT be allowed to shrink the terminal to nothing, nor grow.
  it("pins the page header as shrink-0 so it cannot eat the terminal's box", () => {
    render(<TerminalPage />);
    const header = screen.getByTestId("terminal-page").firstElementChild as HTMLElement;
    expect(classesOf(header)).toContain("shrink-0");
  });

  // Documents the jsdom limitation explicitly rather than pretending otherwise.
  it("cannot measure real geometry here — jsdom reports 0 for every rect", () => {
    render(<TerminalPage />);
    const r = screen.getByTestId("local-terminal-surface").getBoundingClientRect();
    expect(r.height).toBe(0);
    expect(r.width).toBe(0);
    // If this ever starts failing, jsdom gained layout and the structural
    // assertions above should be upgraded to real rect assertions.
  });
});
