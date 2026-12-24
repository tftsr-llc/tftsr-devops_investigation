import React from "react";
import { describe, it, expect, vi, beforeEach } from "vitest";
import { render, screen, fireEvent, waitFor } from "@testing-library/react";
import { LocalTerminalTab } from "@/components/dock/LocalTerminalTab";

/**
 * Shared across every FakeTerminal instance so the focus assertions below do
 * not have to reach into the mock's instance list.
 *
 * This spy exists because `FakeTerminal` originally defined NO `focus` method:
 * `focusTerminal()` bails out early on `typeof term.focus !== "function"`, so
 * this whole suite silently exercised the defensive early-return path and could
 * not have caught a regression where the component stopped focusing its
 * terminal (the "I can't type anything" bug). With `focus` present the stub now
 * follows the same path as the real xterm instance, and the two cases at the
 * bottom of this file pin that the component actually calls it.
 */
const focusSpy = vi.fn();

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

// jsdom lacks a real xterm renderer; stub the addons/xterm interactions that
// would otherwise throw when `.fit()`/`.open()` run against a detached node,
// mirroring how ShellTab's own tests (if any) would need to guard this.
vi.mock("@xterm/xterm", () => {
  class FakeTerminal {
    onData = vi.fn();
    onResize = vi.fn();
    open = vi.fn();
    write = vi.fn();
    reset = vi.fn();
    dispose = vi.fn();
    loadAddon = vi.fn();
    // Required: without it `focusTerminal()` returns false on the
    // `typeof term.focus !== "function"` guard and every focus code path in the
    // component becomes untested. See the focusSpy comment at the top.
    focus = focusSpy;
    options: Record<string, unknown> = {};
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

import { startLocalTerminalSessionCmd, terminatePtySessionCmd } from "@/lib/tauriCommands";
const mockStart = startLocalTerminalSessionCmd as unknown as ReturnType<typeof vi.fn>;

describe("LocalTerminalTab", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    listenHandlers = {};
    mockStart.mockResolvedValue("session-1");
  });

  it("starts the session immediately on non-Windows (no picker)", async () => {
    render(<LocalTerminalTab isWindows={false} />);
    await waitFor(() => expect(mockStart).toHaveBeenCalledTimes(1));
    expect(mockStart).toHaveBeenCalledWith(undefined, undefined);
    expect(screen.queryByText(/command prompt/i)).not.toBeInTheDocument();
    expect(screen.queryByText(/powershell/i)).not.toBeInTheDocument();
  });

  it("shows a shell picker on Windows and does not start a session yet", () => {
    render(<LocalTerminalTab isWindows={true} />);
    expect(mockStart).not.toHaveBeenCalled();
    expect(screen.getByText(/command prompt/i)).toBeInTheDocument();
    expect(screen.getByText(/powershell/i)).toBeInTheDocument();
  });

  it("starts the session with 'cmd' after the user picks Command Prompt", async () => {
    render(<LocalTerminalTab isWindows={true} />);
    fireEvent.click(screen.getByRole("button", { name: /command prompt/i }));
    await waitFor(() => expect(mockStart).toHaveBeenCalledTimes(1));
    expect(mockStart).toHaveBeenCalledWith("cmd", undefined);
  });

  it("starts the session with 'powershell' after the user picks PowerShell", async () => {
    render(<LocalTerminalTab isWindows={true} />);
    fireEvent.click(screen.getByRole("button", { name: /powershell/i }));
    await waitFor(() => expect(mockStart).toHaveBeenCalledTimes(1));
    expect(mockStart).toHaveBeenCalledWith("powershell", undefined);
  });

  it("shows an error if starting the session fails", async () => {
    mockStart.mockRejectedValueOnce(new Error("spawn failed"));
    render(<LocalTerminalTab isWindows={false} />);
    // Scoped to the alert: the message now also appears in the on-screen
    // diagnostics panel (deliberately — the packaged app has no devtools), so a
    // bare document-wide getByText matches two nodes and throws.
    await waitFor(() =>
      expect(screen.getByTestId("local-terminal-error")).toHaveTextContent(/spawn failed/i)
    );
  });

  it("terminates the PTY session if unmounted while start is pending (WARNING #4 regression)", async () => {
    // Simulate a slow-resolving startLocalTerminalSessionCmd so we can
    // unmount before it settles.
    let resolveStart: (sid: string) => void = () => {};
    mockStart.mockImplementationOnce(
      () =>
        new Promise<string>((resolve) => {
          resolveStart = resolve;
        })
    );

    const { unmount } = render(<LocalTerminalTab isWindows={false} />);
    await waitFor(() => expect(mockStart).toHaveBeenCalledTimes(1));

    // Unmount before the pending start resolves -- the cleanup function
    // runs now, while sessionIdRef.current is still null (start hasn't
    // resolved yet), so historically nothing would tear down and the
    // eventual sid would leak as an orphaned PTY process.
    unmount();

    // Now let the pending start resolve.
    resolveStart("session-orphaned");
    await waitFor(() =>
      expect(terminatePtySessionCmd).toHaveBeenCalledWith("session-orphaned")
    );
  });

  // ── keyboard focus ────────────────────────────────────────────────────────
  // These are the assertions that make `FakeTerminal.focus` worth having. xterm
  // reads keystrokes only through its off-screen helper textarea, and that
  // textarea gets key events only while it holds DOM focus; `term.open(el)` does
  // NOT focus it. A dock terminal that renders output but drops every keypress
  // is exactly the reported bug, so the dock surface pins both moments focus is
  // taken: on mount, and on a click in the terminal body.
  it("focuses the xterm instance on mount so the dock terminal is typable without a click", async () => {
    render(<LocalTerminalTab isWindows={false} />);
    await waitFor(() => expect(focusSpy).toHaveBeenCalled());
  });

  it("refocuses the xterm instance when the terminal body is clicked", async () => {
    render(<LocalTerminalTab isWindows={false} />);
    await waitFor(() => expect(focusSpy).toHaveBeenCalled());
    focusSpy.mockClear();

    fireEvent.mouseDown(screen.getByTestId("local-terminal-surface"));

    expect(focusSpy).toHaveBeenCalled();
  });
});
