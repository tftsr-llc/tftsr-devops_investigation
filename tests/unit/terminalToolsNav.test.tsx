// Copyright (c) 2025 Shaun Arman
// MIT License - see LICENSE file for details

/**
 * Regression tests for the two user-reported beta bugs in the local Terminal
 * feature (v4.0.0-beta.26):
 *
 *  1. **Wrong location** — Terminal was a standalone sidebar `<button>` that
 *     opened a bottom-dock tab, instead of a route-based page living under the
 *     `Tools` nav group next to Kubernetes / Proxmox / Database / Remote Desktop.
 *
 *  2. **"Clicking Terminal does nothing"** — the real cause was a layout defect,
 *     not a broken command: `<BottomPanel />` was rendered as a *sibling after*
 *     the `grid h-screen` app shell. `h-screen` pins the grid to exactly the
 *     viewport height, so the panel was laid out starting at y == innerHeight,
 *     i.e. entirely below the fold, with `html`/`body` at their default
 *     `overflow: visible` and no scroll affordance anywhere in the chrome.
 *     Measured in a real browser against the unfixed build: viewport 437px,
 *     panel rect top=437 bottom=757 height=320 — visible:visible, display:flex,
 *     a fully rendered 284px-tall terminal that no user could ever see.
 *     The guard below is structural because jsdom has no layout engine.
 */

import { describe, it, expect, vi, beforeEach } from "vitest";
import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { MemoryRouter } from "react-router-dom";

// ── Heavy leaf dependencies stubbed so <App /> can mount in jsdom ────────────
vi.mock("monaco-editor", () => ({
  editor: { create: vi.fn(), defineTheme: vi.fn(), setTheme: vi.fn() },
  languages: {
    register: vi.fn(),
    setMonarchTokensProvider: vi.fn(),
    registerCompletionItemProvider: vi.fn(),
    setLanguageConfiguration: vi.fn(),
    CompletionItemKind: {},
    CompletionItemInsertTextRule: {},
  },
  KeyMod: {},
  KeyCode: {},
}));
vi.mock("@monaco-editor/react", () => ({
  default: () => null,
  loader: { config: vi.fn() },
}));
// The xterm stub mirrors the richer one in `terminalKeyboardFocus.test.tsx`:
// `focus` must exist (otherwise `focusTerminal()` short-circuits on its
// `typeof term.focus !== "function"` guard, making this file silently dependent
// on that helper staying defensive), `options` must exist because the terminal
// components assign into it, and `onData`/`onResize` must return disposables
// because the components call `.dispose()` on them in effect cleanup. Without
// these, tightening `focusTerminal` would break this file for reasons that have
// nothing to do with the nav/layout concern it actually guards.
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
    options: Record<string, unknown> = {};
  },
}));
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

import App from "@/App";
import {
  useBottomPanelStore,
  BottomPanelTabType,
} from "@/stores/bottomPanelStore";

function renderApp(route = "/") {
  return render(
    <MemoryRouter initialEntries={[route]}>
      <App />
    </MemoryRouter>
  );
}

beforeEach(() => {
  useBottomPanelStore.setState({
    isOpen: false,
    tabs: [],
    activeTabId: null,
    nextTabIndex: 1,
  });
});

// ─── Bug #1: Terminal belongs under the Tools nav group ──────────────────────

describe("Terminal nav placement (bug #1)", () => {
  it("exposes Terminal as a child of the Tools group, alongside its peers", async () => {
    const user = userEvent.setup();
    renderApp();

    // Tools is a collapsible group; it starts collapsed.
    const toolsToggle = screen.getByRole("button", { name: "Tools" });
    expect(toolsToggle).toHaveAttribute("aria-expanded", "false");
    await user.click(toolsToggle);
    expect(toolsToggle).toHaveAttribute("aria-expanded", "true");

    // The group's children render into the sibling container created by
    // SidebarNav's recursive `depth > 0` branch.
    const group = toolsToggle.parentElement as HTMLElement;
    const groupScope = within(group);

    // Terminal must be a real route link (not a button) inside Tools, and must
    // sit next to the peers the user named.
    const terminalLink = groupScope.getByRole("link", { name: "Terminal" });
    expect(terminalLink).toHaveAttribute("href", "/terminal");

    for (const peer of ["Kubernetes", "Remote Desktop"]) {
      expect(groupScope.getByRole("link", { name: peer })).toBeInTheDocument();
    }
    // Proxmox and Database are nested sub-groups, rendered as toggles.
    for (const peer of ["Proxmox", "Database"]) {
      expect(groupScope.getByRole("button", { name: peer })).toBeInTheDocument();
    }
  });

  it("no longer renders the standalone 'New local terminal' sidebar button", () => {
    renderApp();
    expect(
      screen.queryByRole("button", { name: "New local terminal" })
    ).toBeNull();
  });

  it("does not lock Terminal behind an entitlement (a generic OS shell is unlicensed)", async () => {
    const user = userEvent.setup();
    const { container } = renderApp();
    await user.click(screen.getByRole("button", { name: "Tools" }));

    const terminalLink = screen.getByRole("link", { name: "Terminal" });
    // Entitlement-gated nav items get a trailing lock badge from NavLockBadge.
    expect(terminalLink.querySelector("svg.lucide-lock")).toBeNull();
    expect(container).toBeTruthy();
  });
});

// ─── Bug #1b: the /terminal route actually renders the page ──────────────────

describe("/terminal route (bug #1)", () => {
  it("renders the full-page local terminal at /terminal", () => {
    renderApp("/terminal");
    expect(screen.getByTestId("terminal-page")).toBeInTheDocument();
    // ...hosting the shared local-terminal view, not a forked copy.
    expect(screen.getByTestId("local-terminal-view")).toBeInTheDocument();
  });
});

// ─── Bug #2: the bottom panel must live inside the viewport ──────────────────

describe("bottom panel is inside the viewport (bug #2 root cause)", () => {
  it("shares a height-constrained flex column with the app grid instead of following an h-screen sibling", () => {
    // Open a LOCAL_TERMINAL tab so BottomPanel renders at all
    // (it returns null when closed or empty).
    useBottomPanelStore.getState().openTab({
      type: BottomPanelTabType.LOCAL_TERMINAL,
      key: "layout-guard",
      title: "Terminal",
      data: {},
    });

    const { container } = renderApp();

    const panel = screen.getByTestId("bottom-panel");
    const grid = container.querySelector<HTMLElement>(
      '[data-testid="app-shell-grid"]'
    );
    expect(grid).not.toBeNull();

    // The defect: the grid itself owned the whole viewport height, so anything
    // rendered after it started below the fold.
    expect(grid!.className).not.toMatch(/\bh-screen\b/);

    // The fix: grid and panel are siblings inside one h-screen flex column,
    // and the grid yields the panel's space via flex-1 + min-h-0.
    const shell = container.querySelector<HTMLElement>(
      '[data-testid="app-shell"]'
    );
    expect(shell).not.toBeNull();
    expect(shell!.className).toMatch(/\bh-screen\b/);
    expect(shell!.className).toMatch(/\bflex-col\b/);
    expect(grid!.parentElement).toBe(shell);
    expect(panel.parentElement).toBe(shell);
    expect(grid!.className).toMatch(/\bmin-h-0\b/);
  });
});
