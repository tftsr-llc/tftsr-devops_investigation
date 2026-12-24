// Copyright (c) 2025 Shaun Arman
// MIT License - see LICENSE file for details

/**
 * Guards for the **on-screen** terminal diagnostics panel.
 *
 * ## Why these tests exist
 *
 * `v4.0.0-beta.28` shipped a real, browser-proven focus fix and the user's
 * terminal still took no input. Diagnosis was impossible because the packaged
 * app has no devtools and the app reported nothing about itself. The user's
 * screenshot then eliminated the entire output path (prompt, colours and block
 * cursor all render), narrowing the fault to input only.
 *
 * These tests pin the diagnostics that split the remaining possibilities
 * WITHOUT another guess:
 *   - `keys received: N` — rises iff `term.onData` fires.
 *   - `focus: …` — live `document.activeElement`; `BODY` is the deaf signature.
 *   - stdin send failures surfaced on screen instead of only inside the xterm
 *     canvas (the user reported no error text at all, so the existing
 *     `.catch()` → `term.write()` path is not observable in practice).
 *
 * ## What these tests CANNOT do
 *
 * jsdom has no layout engine and no real xterm here (the Terminal class is
 * mocked), so nothing below proves a glyph was painted or that a real keystroke
 * reaches a real helper textarea. They prove the *reporting* is wired and
 * honest. Real-rendering evidence has to come from a browser
 * (`tests/unit/distXtermCss.test.ts` covers the bundle half) or from the user's
 * screen.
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

const onDataHandlers: Array<(data: string) => void> = [];
let openedInto: HTMLElement | null = null;

vi.mock("@xterm/xterm", () => {
  class FakeTerminal {
    onData = vi.fn((cb: (data: string) => void) => {
      onDataHandlers.push(cb);
      return { dispose: vi.fn() };
    });
    onResize = vi.fn(() => ({ dispose: vi.fn() }));
    // The fake mimics the one thing the diagnostics measure: xterm inserting
    // its own DOM (including the helper textarea) into the container.
    open = vi.fn((el: HTMLElement) => {
      openedInto = el;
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
import { startLocalTerminalSessionCmd, sendPtyStdinCmd } from "@/lib/tauriCommands";

const mockStart = startLocalTerminalSessionCmd as unknown as ReturnType<typeof vi.fn>;
const mockStdin = sendPtyStdinCmd as unknown as ReturnType<typeof vi.fn>;

const FULL_ID = "0193f2a1-7c4e-7a10-9f3b-2f6d5c8e4b21";

beforeEach(() => {
  vi.clearAllMocks();
  listenHandlers = {};
  onDataHandlers.length = 0;
  openedInto = null;
  mockStart.mockResolvedValue(FULL_ID);
  mockStdin.mockResolvedValue(undefined);
});

function panel() {
  return screen.getByTestId("local-terminal-diagnostics");
}

/**
 * The panel is collapsed by default (it must not eat the terminal's height), so
 * any assertion about a detail row has to open it first — exactly as the user
 * would when asked to read it out.
 */
async function expand() {
  if (panel().querySelector("[data-testid=local-terminal-diagnostics-body]")) return;
  await act(async () => {
    fireEvent.click(panel().querySelector("button")!);
  });
}

// ─── The panel exists and is reachable without devtools ──────────────────────

describe("terminal diagnostics panel — presence", () => {
  it("renders on the terminal surface so a user with no devtools can read it", async () => {
    render(<LocalTerminalView isWindows={false} />);
    await waitFor(() => expect(panel()).toBeInTheDocument());
  });

  it("reports xterm construction and open() having run", async () => {
    render(<LocalTerminalView isWindows={false} />);
    await waitFor(() => expect(openedInto).not.toBeNull());
    await expand();
    expect(panel()).toHaveTextContent(/xterm created:\s*yes/i);
    expect(panel()).toHaveTextContent(/open\(\) ran:\s*yes/i);
  });

  it("reports whether xterm's helper textarea exists — the input entry point", async () => {
    render(<LocalTerminalView isWindows={false} />);
    await expand();
    await waitFor(() => expect(panel()).toHaveTextContent(/helper textarea:\s*present/i));
  });

  it("reports the container and xterm screen boxes in pixels", async () => {
    render(<LocalTerminalView isWindows={false} />);
    // jsdom reports 0×0 for everything (no layout engine), which is exactly the
    // string a collapsed real container would produce — so this asserts the
    // measurement is REPORTED, not that a specific size is correct.
    await expand();
    await waitFor(() => expect(panel()).toHaveTextContent(/container:/i));
    expect(panel()).toHaveTextContent(/xterm screen:/i);
  });

  it("reports PTY listener registration as a count out of three", async () => {
    render(<LocalTerminalView isWindows={false} />);
    await expand();
    await waitFor(() => expect(panel()).toHaveTextContent(/listeners:\s*3\s*\/\s*3/i));
  });
});

// ─── The decisive field: keys received ───────────────────────────────────────

describe("terminal diagnostics panel — keystroke counter (the decisive split)", () => {
  it("starts at zero", async () => {
    render(<LocalTerminalView isWindows={false} />);
    await expand();
    await waitFor(() => expect(panel()).toHaveTextContent(/keys received:\s*0/i));
  });

  it("increments for every onData event, proving xterm sees key events", async () => {
    render(<LocalTerminalView isWindows={false} />);
    await waitFor(() => expect(onDataHandlers.length).toBeGreaterThan(0));

    const emit = onDataHandlers[onDataHandlers.length - 1]!;
    await act(async () => {
      emit("l");
      emit("s");
    });

    await expand();
    await waitFor(() => expect(panel()).toHaveTextContent(/keys received:\s*2/i));
  });

  it("counts keys even when the downstream stdin send fails", async () => {
    // This is the whole point of separating the two numbers: a rising key count
    // with a failing send localises the bug to IPC/backend, not to focus.
    mockStdin.mockRejectedValue("send_pty_stdin not registered");
    render(<LocalTerminalView isWindows={false} />);
    await waitFor(() => expect(onDataHandlers.length).toBeGreaterThan(0));

    await act(async () => {
      onDataHandlers[onDataHandlers.length - 1]!("x");
    });

    await expand();
    await waitFor(() => expect(panel()).toHaveTextContent(/keys received:\s*1/i));
  });
});

// ─── A failing stdin send must be visible ON SCREEN ──────────────────────────

describe("terminal diagnostics panel — stdin failures are surfaced", () => {
  it("shows the rejection message from sendPtyStdinCmd in the panel", async () => {
    mockStdin.mockRejectedValue("ENTITLEMENT_REQUIRED:KUBERNETES");
    render(<LocalTerminalView isWindows={false} />);
    await waitFor(() => expect(onDataHandlers.length).toBeGreaterThan(0));

    await act(async () => {
      onDataHandlers[onDataHandlers.length - 1]!("x");
    });

    await expand();
    await waitFor(() =>
      expect(panel()).toHaveTextContent(/ENTITLEMENT_REQUIRED:KUBERNETES/)
    );
  });

  it("reports keys delivered to the backend separately from keys received", async () => {
    render(<LocalTerminalView isWindows={false} />);
    await waitFor(() => expect(onDataHandlers.length).toBeGreaterThan(0));

    await act(async () => {
      onDataHandlers[onDataHandlers.length - 1]!("a");
    });

    await expand();
    await waitFor(() => expect(panel()).toHaveTextContent(/keys sent to shell:\s*1/i));
  });
});

// ─── Focus readout ───────────────────────────────────────────────────────────

describe("terminal diagnostics panel — live focus readout", () => {
  it("reports document.activeElement so the user can watch it while typing", async () => {
    render(<LocalTerminalView isWindows={false} />);
    await expand();
    await waitFor(() => expect(panel()).toHaveTextContent(/keyboard focus:/i));
  });

  it("updates the focus readout on a focus change in the document", async () => {
    render(<LocalTerminalView isWindows={false} />);
    await waitFor(() => expect(panel()).toBeInTheDocument());
    // Expand BEFORE moving focus: clicking the toggle itself takes focus, which
    // would otherwise be the value under test.
    await expand();
    await waitFor(() => expect(panel()).toHaveTextContent(/keyboard focus:/i));

    const probe = document.createElement("input");
    probe.className = "focus-probe";
    document.body.appendChild(probe);
    await act(async () => {
      probe.focus();
      fireEvent.focusIn(probe);
    });

    await waitFor(() => expect(panel()).toHaveTextContent(/INPUT\.focus-probe/));
    probe.remove();
  });
});

// ─── The panel must not starve the terminal it is diagnosing ─────────────────

describe("terminal diagnostics panel — must not steal the terminal's height", () => {
  // Measured in a real browser against the PRODUCTION build: an expanded
  // panel measured ~190px tall, cutting the xterm surface from 619px to 459px
  // at 1280x800 and to 259px at the app's 960x600 minimum. A diagnostics panel
  // that shrinks the terminal by that much would be its own bug report.
  it("caps its own height and scrolls internally instead of growing", async () => {
    render(<LocalTerminalView isWindows={false} />);
    await waitFor(() => expect(panel()).toBeInTheDocument());

    const toggle = panel().querySelector("button")!;
    await act(async () => {
      fireEvent.click(toggle);
    });
    const body = panel().querySelector("[data-testid=local-terminal-diagnostics-body]");
    expect(body).not.toBeNull();
    const cls = body!.getAttribute("class") ?? "";
    expect(cls).toMatch(/overflow-y-auto/);
    expect(cls).toMatch(/max-h-/);
  });

  // Measured in a real browser on the PRODUCTION build: an expanded panel
  // measured ~190px tall, leaving 459px of terminal at 1280x800 and 259px at
  // the app's 960x600 minimum window size. Collapsed-by-default keeps the
  // decisive "keys received" counter visible in a one-line strip and gives
  // the height back.
  it("is collapsed by default so it costs one line, not a third of the terminal", async () => {
    render(<LocalTerminalView isWindows={false} />);
    await waitFor(() => expect(panel()).toBeInTheDocument());
    expect(panel().querySelector("[data-testid=local-terminal-diagnostics-body]")).toBeNull();
    // …but the number that splits the bug is still on screen.
    expect(panel()).toHaveTextContent(/keys received:\s*0/i);
  });

  it("stays shrink-0 so it never expands into the terminal's flex space", async () => {
    render(<LocalTerminalView isWindows={false} />);
    await waitFor(() => expect(panel()).toBeInTheDocument());
    expect(panel().getAttribute("class") ?? "").toMatch(/shrink-0/);
  });

  it("can be expanded and collapsed again, with the key counter always visible", async () => {
    render(<LocalTerminalView isWindows={false} />);
    await waitFor(() => expect(panel()).toBeInTheDocument());

    await expand();
    expect(panel().querySelector("[data-testid=local-terminal-diagnostics-body]")).not.toBeNull();

    await act(async () => {
      fireEvent.click(panel().querySelector("button")!);
    });

    expect(panel().querySelector("[data-testid=local-terminal-diagnostics-body]")).toBeNull();
    // Collapsed still reports the decisive number in the header strip.
    expect(panel()).toHaveTextContent(/keys received:\s*0/i);
  });
});


describe("terminal diagnostics panel — no leaks", () => {
  it("never prints the full PTY session id (it is a capability handle)", async () => {
    render(<LocalTerminalView isWindows={false} />);
    await expand();
    await waitFor(() => expect(panel()).toHaveTextContent(/PTY session:\s*started/i));

    expect(panel().textContent ?? "").not.toContain(FULL_ID);
    // A correlatable prefix is fine and useful against backend logs.
    expect(panel()).toHaveTextContent(/0193f2a1/);
  });

  it("renders backend error text as inert text, never as HTML", async () => {
    mockStart.mockRejectedValue('<img src=x onerror="alert(1)">');
    render(<LocalTerminalView isWindows={false} />);

    await expand();
    await waitFor(() => expect(panel()).toHaveTextContent(/onerror/));
    // The payload survives as a literal string; no element was created from it.
    expect(panel().querySelector("img")).toBeNull();
  });

  it("reports the session failure in the panel as well as the alert", async () => {
    mockStart.mockRejectedValue("PTY spawn refused");
    render(<LocalTerminalView isWindows={false} />);
    await expand();
    await waitFor(() => expect(panel()).toHaveTextContent(/FAILED/));
    expect(panel()).toHaveTextContent(/PTY spawn refused/);
  });
});
