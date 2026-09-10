// Copyright (c) 2025 Shaun Arman
// MIT License - see LICENSE file for details

/**
 * Tests for `LocalTerminalView` — the single shared implementation of the
 * xterm + PTY plumbing, used by BOTH the bottom-dock `LocalTerminalTab` and
 * the route-based `TerminalPage`. There is deliberately no second copy of this
 * wiring; these tests are what keep it that way honest.
 *
 * The error-rendering tests are the regression guard for the *second half* of
 * user-reported bug #2: even once the panel/page is on-screen, a rejected
 * `start_local_terminal_session` used to leave a blank void, because the only
 * feedback was an xterm `write()` into a canvas nobody could read plus a
 * low-contrast one-line strip. Now failure renders a prominent, role="alert"
 * block with a retry affordance.
 */

import { describe, it, expect, vi, beforeEach } from "vitest";
import { render, screen, waitFor, fireEvent } from "@testing-library/react";
import userEvent from "@testing-library/user-event";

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
  startLocalTerminalSessionCmd: vi.fn().mockResolvedValue("session-1"),
  sendPtyStdinCmd: vi.fn().mockResolvedValue(undefined),
  resizePtySessionCmd: vi.fn().mockResolvedValue(undefined),
  terminatePtySessionCmd: vi.fn().mockResolvedValue(undefined),
}));

// The xterm mock records `focus` calls on a module-level spy rather than a
// per-instance one, so a test can PROVE focus was requested instead of the mock
// silently absorbing the call.
const focusSpy = vi.fn();
const onDataHandlers: Array<(data: string) => void> = [];

vi.mock("@xterm/xterm", () => {
  class FakeTerminal {
    onData = vi.fn((cb: (data: string) => void) => {
      onDataHandlers.push(cb);
      return { dispose: vi.fn() };
    });
    onResize = vi.fn(() => ({ dispose: vi.fn() }));
    open = vi.fn();
    write = vi.fn();
    reset = vi.fn();
    dispose = vi.fn();
    loadAddon = vi.fn();
    focus = focusSpy;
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
import { LocalTerminalTab } from "@/components/dock/LocalTerminalTab";
import { startLocalTerminalSessionCmd, sendPtyStdinCmd } from "@/lib/tauriCommands";

const mockStart = startLocalTerminalSessionCmd as unknown as ReturnType<
  typeof vi.fn
>;
const mockStdin = sendPtyStdinCmd as unknown as ReturnType<typeof vi.fn>;

beforeEach(() => {
  vi.clearAllMocks();
  listenHandlers = {};
  onDataHandlers.length = 0;
  mockStart.mockResolvedValue("session-1");
});

// ─── Happy path ──────────────────────────────────────────────────────────────

describe("LocalTerminalView — session start", () => {
  it("starts a local terminal session on mount (non-Windows: no picker)", async () => {
    render(<LocalTerminalView isWindows={false} />);
    await waitFor(() => expect(mockStart).toHaveBeenCalledTimes(1));
    // No shell choice is sent on non-Windows; the backend ignores it anyway.
    expect(mockStart).toHaveBeenCalledWith(undefined, undefined);
    expect(screen.getByTestId("local-terminal-view")).toBeInTheDocument();
  });

  it("forwards the requested cwd to the backend", async () => {
    render(<LocalTerminalView isWindows={false} data={{ cwd: "/tmp/x" }} />);
    await waitFor(() =>
      expect(mockStart).toHaveBeenCalledWith(undefined, "/tmp/x")
    );
  });
});

// ─── Bug #2 guard: a rejected start must be VISIBLE ──────────────────────────

describe("LocalTerminalView — visible failure (bug #2 guard)", () => {
  it("renders a prominent alert, not a blank void, when the session fails to start", async () => {
    mockStart.mockRejectedValue(new Error("PTY spawn refused"));

    render(<LocalTerminalView isWindows={false} />);

    // The message must be exposed as an assertive alert to the accessibility
    // tree — a silently-styled div is exactly the "nothing happened" failure
    // the user reported.
    const alert = await screen.findByRole("alert");
    expect(alert).toHaveAttribute("data-testid", "local-terminal-error");
    expect(alert).toHaveTextContent(/Failed to start local terminal/i);
    expect(alert).toHaveTextContent(/PTY spawn refused/);
  });

  it("surfaces non-Error rejection values (bare strings from Tauri) too", async () => {
    // Tauri's invoke rejects with a plain String from Rust's Err(String),
    // never an Error instance — the most likely real-world shape.
    mockStart.mockRejectedValue("start_local_terminal_session not registered");

    render(<LocalTerminalView isWindows={false} />);

    const alert = await screen.findByRole("alert");
    expect(alert).toHaveTextContent(/not registered/);
  });

  it("offers a retry that re-invokes the backend command", async () => {
    const user = userEvent.setup();
    mockStart.mockRejectedValueOnce("transient failure");

    render(<LocalTerminalView isWindows={false} />);
    await screen.findByRole("alert");
    expect(mockStart).toHaveBeenCalledTimes(1);

    mockStart.mockResolvedValue("session-2");
    await user.click(screen.getByRole("button", { name: /retry/i }));

    await waitFor(() => expect(mockStart).toHaveBeenCalledTimes(2));
    await waitFor(() =>
      expect(screen.queryByRole("alert")).toBeNull()
    );
  });
});

// ─── Windows picker branch survives the refactor ─────────────────────────────

describe("LocalTerminalView — Windows shell picker", () => {
  it("withholds session start until the user picks a shell", async () => {
    const user = userEvent.setup();
    render(<LocalTerminalView isWindows={true} />);

    expect(screen.getByTestId("local-terminal-shell-picker")).toBeInTheDocument();
    expect(mockStart).not.toHaveBeenCalled();

    await user.click(screen.getByRole("button", { name: "PowerShell" }));
    await waitFor(() => expect(mockStart).toHaveBeenCalledWith("powershell", undefined));
  });

  it("passes 'cmd' when Command Prompt is chosen", async () => {
    const user = userEvent.setup();
    render(<LocalTerminalView isWindows={true} />);
    await user.click(screen.getByRole("button", { name: "Command Prompt" }));
    await waitFor(() => expect(mockStart).toHaveBeenCalledWith("cmd", undefined));
  });

  it("only ever sends allowlisted shell tokens — never a free-form string", async () => {
    const user = userEvent.setup();
    render(<LocalTerminalView isWindows={true} />);

    // The picker is a closed set of two buttons; there is no text input that
    // could smuggle an arbitrary executable into the PTY spawn path.
    expect(screen.queryByRole("textbox")).toBeNull();
    const buttons = screen
      .getAllByRole("button")
      .map((b) => b.textContent?.trim());
    expect(buttons.sort()).toEqual(["Command Prompt", "PowerShell"]);

    await user.click(screen.getByRole("button", { name: "PowerShell" }));
    const sentChoice = mockStart.mock.calls[0]![0];
    expect(["cmd", "powershell"]).toContain(sentChoice);
  });
});

// ─── The dock tab must reuse the shared view, not fork it ────────────────────

describe("LocalTerminalTab still works and delegates to the shared view", () => {
  it("renders the shared LocalTerminalView and starts a session", async () => {
    render(<LocalTerminalTab isWindows={false} />);
    await waitFor(() => expect(mockStart).toHaveBeenCalledTimes(1));
    expect(screen.getByTestId("local-terminal-view")).toBeInTheDocument();
    // Back-compat: the original test id the dock tests assert on is preserved.
    expect(screen.getByTestId("local-terminal-tab")).toBeInTheDocument();
  });

  it("shows the same visible error as the page when start fails", async () => {
    mockStart.mockRejectedValue("boom");
    render(<LocalTerminalTab isWindows={false} />);
    const alert = await screen.findByRole("alert");
    expect(alert).toHaveTextContent(/boom/);
  });
});

// ─── Bug #3 guard: the terminal must accept KEYBOARD INPUT ───────────────────
//
// The user could see output but could not type. xterm delivers keystrokes only
// through its internal helper textarea, which needs DOM focus; nothing in the
// app ever called `term.focus()`. Real-browser evidence: with no focus() call,
// `document.activeElement` stayed `BODY` and CDP-dispatched keys produced zero
// `onData` events; after `term.focus()` the same keys arrived immediately.

describe("LocalTerminalView — keyboard focus (bug #3 guard)", () => {
  it("focuses the xterm instance on mount so it is typable without a click", async () => {
    render(<LocalTerminalView isWindows={false} />);
    await waitFor(() => expect(focusSpy).toHaveBeenCalled());
  });

  it("refocuses the terminal when the user clicks the terminal body", async () => {
    render(<LocalTerminalView isWindows={false} />);
    await waitFor(() => expect(focusSpy).toHaveBeenCalled());
    focusSpy.mockClear();

    fireEvent.mouseDown(screen.getByTestId("local-terminal-surface"));

    expect(focusSpy).toHaveBeenCalled();
  });

  it("routes typed data to sendPtyStdinCmd (the end-to-end input path)", async () => {
    render(<LocalTerminalView isWindows={false} />);
    await waitFor(() => expect(onDataHandlers.length).toBeGreaterThan(0));

    onDataHandlers[onDataHandlers.length - 1]!("ls\r");

    expect(mockStdin).toHaveBeenCalledWith("session-1", "ls\r");
  });

  it("waits for the Windows shell choice before focusing — no focus on the picker", () => {
    render(<LocalTerminalView isWindows={true} />);
    expect(screen.getByTestId("local-terminal-shell-picker")).toBeInTheDocument();
    expect(focusSpy).not.toHaveBeenCalled();
  });
});
