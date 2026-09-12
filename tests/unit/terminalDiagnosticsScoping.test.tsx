// Copyright (c) 2025 Shaun Arman
// MIT License - see LICENSE file for details

/**
 * Guards that the diagnostics panel can never report a FALSE HEALTHY state.
 *
 * ## Why this file exists separately from `terminalDiagnosticsPanel.test.tsx`
 *
 * That file's `@xterm/xterm` mock always builds xterm's DOM inside the
 * container, which is the healthy case. The failure this file pins needs the
 * OPPOSITE: a mounted container into which xterm built *nothing*. So the fake
 * here builds DOM only for the SECOND and later terminals, letting one healthy
 * and one broken instance coexist in the same document.
 *
 * ## The bug being pinned
 *
 * `measure()` used to fall back to a document-wide `querySelector` when the
 * container lookup missed:
 *
 * ```ts
 * container?.querySelector(sel) ?? document.querySelector(sel) ?? null
 * ```
 *
 * Two `LocalTerminalView`s can be mounted at once — the dock tab
 * (`LocalTerminalTab`) and the full-page route both render one. If xterm failed
 * to build its DOM inside THIS container, that fallback found the OTHER
 * terminal's `.xterm-screen` / `.xterm-helper-textarea` and printed a healthy
 * box and `present`, hiding the exact fault the panel exists to expose. A
 * diagnostics panel that reports "everything is fine" while the terminal is
 * dead is worse than no panel: it costs a whole release cycle.
 *
 * ## Why every assertion forces a re-measure first
 *
 * The panel measures on mount, then on a 500ms timer and on `focusin`/`focusout`.
 * At mount time xterm has not called `open()` yet, so BOTH panels legitimately
 * read `MISSING` — asserting straight after `render()` would pass whether or not
 * the fallback exists. That trap was hit while writing this file. `refresh()`
 * below dispatches a document `focusin`, which is what the panel actually
 * subscribes to, so the assertions run against a reading taken after the DOM
 * settled.
 *
 * jsdom has no layout engine, so every rect is 0×0 here. That does not weaken
 * these assertions — they turn on *which element was found at all*
 * (`element missing` vs a measured box, `MISSING` vs `present`), not on
 * pixel values.
 */

import { describe, it, expect, vi, beforeEach } from "vitest";
import { render, screen, waitFor, fireEvent, act } from "@testing-library/react";

type TerminalEventHandler = (event: { payload: unknown }) => void;
let listenHandlers: Record<string, TerminalEventHandler> = {};

vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn((eventName: string, handler: TerminalEventHandler) => {
    listenHandlers[eventName] = handler;
    return Promise.resolve(() => {
      delete listenHandlers[eventName];
    });
  }),
}));

vi.mock("@/lib/tauriCommands", () => ({
  startLocalTerminalSessionCmd: vi.fn().mockResolvedValue("0193f2a1-7c4e-7a10-9f3b-2f6d5c8e4b21"),
  sendPtyStdinCmd: vi.fn().mockResolvedValue(undefined),
  resizePtySessionCmd: vi.fn().mockResolvedValue(undefined),
  terminatePtySessionCmd: vi.fn().mockResolvedValue(undefined),
}));

/** How many terminals have been `open()`ed so far in this test. */
let openCount = 0;
/** Containers passed to `open()`, in mount order. */
const openedInto: HTMLElement[] = [];

vi.mock("@xterm/xterm", () => {
  class FakeTerminal {
    onData = vi.fn(() => ({ dispose: vi.fn() }));
    onResize = vi.fn(() => ({ dispose: vi.fn() }));
    open = vi.fn((el: HTMLElement) => {
      openCount += 1;
      openedInto.push(el);
      // The FIRST terminal is the broken one: `open()` ran but xterm built no
      // DOM inside the container — precisely the state the panel must surface
      // as NOT RENDERING / MISSING rather than borrowing its neighbour's.
      if (openCount === 1) return;
      const xterm = document.createElement("div");
      xterm.className = "xterm";
      const screenDiv = document.createElement("div");
      screenDiv.className = "xterm-screen";
      const helper = document.createElement("textarea");
      helper.className = "xterm-helper-textarea";
      xterm.appendChild(helper);
      xterm.appendChild(screenDiv);
      el.appendChild(xterm);
    });
    write = vi.fn();
    reset = vi.fn();
    dispose = vi.fn();
    loadAddon = vi.fn();
    focus = vi.fn();
  }
  return { Terminal: FakeTerminal };
});
vi.mock("@xterm/addon-fit", () => {
  class FakeFitAddon {
    fit = vi.fn();
    dispose = vi.fn();
  }
  return { FitAddon: FakeFitAddon };
});
vi.mock("@xterm/addon-web-links", () => {
  class FakeWebLinksAddon {
    dispose = vi.fn();
  }
  return { WebLinksAddon: FakeWebLinksAddon };
});

import { LocalTerminalView } from "@/components/terminal/LocalTerminalView";

beforeEach(() => {
  vi.clearAllMocks();
  listenHandlers = {};
  openCount = 0;
  openedInto.length = 0;
  document.body.className = "";
});

function panels(): HTMLElement[] {
  return screen.getAllByTestId("local-terminal-diagnostics");
}

/** Expand a collapsed panel, as the user would when asked to read it out. */
async function expand(p: HTMLElement) {
  if (p.querySelector("[data-testid=local-terminal-diagnostics-body]")) return;
  await act(async () => {
    fireEvent.click(p.querySelector("button")!);
  });
}

/**
 * Force every mounted panel to re-measure NOW.
 *
 * Without this the assertions read the mount-time snapshot, taken before
 * `open()` ran, where every panel honestly reports `MISSING` — which would make
 * the scoping guards pass with or without the fix.
 */
async function refresh() {
  await act(async () => {
    fireEvent.focusIn(document.body);
  });
}

/** The `<dd>` paired with the `<dt>` whose label matches. */
function row(p: HTMLElement, label: RegExp): HTMLElement | undefined {
  const dt = Array.from(p.querySelectorAll("dt")).find((el) => label.test(el.textContent ?? ""));
  return (dt?.nextElementSibling as HTMLElement | null) ?? undefined;
}

describe("terminal diagnostics — measurements are scoped to THIS instance", () => {
  it("reports a broken terminal as broken even while a healthy sibling is mounted", async () => {
    render(
      <>
        <LocalTerminalView isWindows={false} />
        <LocalTerminalView isWindows={false} />
      </>
    );

    // Both mounted, and only the second got xterm DOM.
    await waitFor(() => expect(openedInto.length).toBe(2));
    expect(openedInto[0]!.querySelector(".xterm-screen")).toBeNull();
    expect(openedInto[1]!.querySelector(".xterm-screen")).not.toBeNull();
    // The document-wide lookup the old fallback used WOULD find something —
    // that is the whole hazard, so assert the hazard is actually present.
    expect(document.querySelector(".xterm-screen")).not.toBeNull();
    expect(document.querySelector(".xterm-helper-textarea")).not.toBeNull();

    const [broken, healthy] = panels();
    await expand(broken!);
    await expand(healthy!);
    await refresh();

    // The healthy one reports honestly, proving the re-measure landed and the
    // scoping did not simply break every reading.
    await waitFor(() => expect(row(healthy!, /helper textarea:/i)?.textContent).toBe("present"));

    // …while the broken instance must NOT borrow its sibling's DOM.
    expect(row(broken!, /helper textarea:/i)?.textContent).toBe("MISSING");
    expect(row(broken!, /xterm screen:/i)?.textContent).toBe("element missing");
  });

  it("flags the broken instance's rows red and leaves the healthy one unflagged", async () => {
    render(
      <>
        <LocalTerminalView isWindows={false} />
        <LocalTerminalView isWindows={false} />
      </>
    );
    await waitFor(() => expect(openedInto.length).toBe(2));

    const [broken, healthy] = panels();
    await expand(broken!);
    await expand(healthy!);
    await refresh();

    await waitFor(() => expect(row(healthy!, /helper textarea:/i)?.textContent).toBe("present"));

    expect(row(broken!, /helper textarea:/i)?.getAttribute("class") ?? "").toMatch(/text-red-300/);
    expect(row(healthy!, /helper textarea:/i)?.getAttribute("class") ?? "").toMatch(
      /text-slate-200/
    );
  });
});

describe("terminal diagnostics — the deaf-terminal flag survives a classed <body>", () => {
  it("still flags keyboard focus red when <body> carries a theme class", async () => {
    // This app toggles a class on the root/body for dark mode. With the old
    // `m.focus === "BODY"` string match, `BODY.dark` stopped being flagged —
    // silently killing the panel's primary signal exactly when it matters.
    document.body.className = "dark";
    render(<LocalTerminalView isWindows={false} />);

    const [p] = panels();
    await expand(p!);
    // Move focus back to <body>: the expand click took it.
    await act(async () => {
      (document.activeElement as HTMLElement | null)?.blur();
      fireEvent.focusIn(document.body);
    });

    await waitFor(() => expect(row(p!, /keyboard focus:/i)?.textContent).toBe("BODY.dark"));
    expect(row(p!, /keyboard focus:/i)?.getAttribute("class") ?? "").toMatch(/text-red-300/);
  });

  it("still flags a bare BODY red (the original signature keeps working)", async () => {
    render(<LocalTerminalView isWindows={false} />);
    const [p] = panels();
    await expand(p!);
    await act(async () => {
      (document.activeElement as HTMLElement | null)?.blur();
      fireEvent.focusIn(document.body);
    });

    await waitFor(() => expect(row(p!, /keyboard focus:/i)?.textContent).toBe("BODY"));
    expect(row(p!, /keyboard focus:/i)?.getAttribute("class") ?? "").toMatch(/text-red-300/);
  });

  it("does not flag the healthy focus target red, classed <body> or not", async () => {
    document.body.className = "dark";
    render(<LocalTerminalView isWindows={false} />);
    await waitFor(() => expect(openedInto.length).toBe(1));

    const [p] = panels();
    await expand(p!);

    // openCount === 1 here, so this instance intentionally has no xterm DOM;
    // stand in a real helper textarea to exercise the healthy branch.
    const probe = document.createElement("textarea");
    probe.className = "xterm-helper-textarea";
    openedInto[0]!.appendChild(probe);
    await act(async () => {
      probe.focus();
      fireEvent.focusIn(probe);
    });

    await waitFor(() =>
      expect(row(p!, /keyboard focus:/i)?.textContent).toBe("TEXTAREA.xterm-helper-textarea")
    );
    expect(row(p!, /keyboard focus:/i)?.getAttribute("class") ?? "").toMatch(/text-slate-200/);
  });

  it("never prints a focused input's VALUE, only its tag and classes", async () => {
    // The panel is designed to be screenshotted; the focused element at that
    // moment may be a password or API-key field.
    render(<LocalTerminalView isWindows={false} />);
    const [p] = panels();
    await expand(p!);

    const secret = document.createElement("input");
    secret.type = "password";
    secret.className = "pw-probe";
    secret.value = "correct-horse-battery-staple";
    secret.setAttribute("data-token", "tok_live_deadbeef");
    document.body.appendChild(secret);
    await act(async () => {
      secret.focus();
      fireEvent.focusIn(secret);
    });

    await waitFor(() => expect(row(p!, /keyboard focus:/i)?.textContent).toBe("INPUT.pw-probe"));
    expect(p!.textContent ?? "").not.toContain("correct-horse-battery-staple");
    expect(p!.textContent ?? "").not.toContain("tok_live_deadbeef");
    secret.remove();
  });
});
