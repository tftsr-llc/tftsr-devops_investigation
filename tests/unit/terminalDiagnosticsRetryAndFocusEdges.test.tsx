// Copyright (c) 2025 Shaun Arman
// MIT License - see LICENSE file for details

/**
 * Guards for four more false-healthy edges found in PR #247's second review
 * pass, after the document-scoping and classed-<body> fixes landed.
 *
 * 1. `xtermCreated`/`openRan` were latched `true` on first success and never
 *    reset by Retry. A retried init failing before its own `term.open()`
 *    would still show "xterm created: yes / open() ran: yes" — state left
 *    over from the PRIOR attempt, not evidence about this one.
 * 2. `stdinError` was set on a failed send but never cleared once a LATER
 *    send succeeds, so a single transient rejection stayed printed for the
 *    life of the session next to a healthy, rising `Keys sent` counter.
 * 3. `formatPixelBox(null, null)` → `"element missing"` was not flagged red
 *    by the row predicate (only the strictly less severe `"...NOT
 *    RENDERING"` 0×0 case was), so a genuinely absent `.xterm-screen`
 *    rendered in the ordinary, unflagged colour.
 * 4. `isDeafFocusTag` matched only `"BODY"`, so `document.activeElement ===
 *    null` (empty tag) — at least as strong a "keys have nowhere to land"
 *    signal — went unflagged.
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
  startLocalTerminalSessionCmd: vi.fn(),
  sendPtyStdinCmd: vi.fn(),
  resizePtySessionCmd: vi.fn().mockResolvedValue(undefined),
  terminatePtySessionCmd: vi.fn().mockResolvedValue(undefined),
}));

const onDataHandlers: Array<(data: string) => void> = [];

vi.mock("@xterm/xterm", () => {
  class FakeTerminal {
    onData = vi.fn((cb: (data: string) => void) => {
      onDataHandlers.push(cb);
      return { dispose: vi.fn() };
    });
    onResize = vi.fn(() => ({ dispose: vi.fn() }));
    open = vi.fn((el: HTMLElement) => {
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
import { formatPixelBox, isDeafFocusTag } from "@/lib/terminalDiagnostics";

const mockStart = startLocalTerminalSessionCmd as unknown as ReturnType<typeof vi.fn>;
const mockStdin = sendPtyStdinCmd as unknown as ReturnType<typeof vi.fn>;

beforeEach(() => {
  vi.clearAllMocks();
  listenHandlers = {};
  onDataHandlers.length = 0;
});

function panel() {
  return screen.getByTestId("local-terminal-diagnostics");
}

async function expand() {
  if (panel().querySelector("[data-testid=local-terminal-diagnostics-body]")) return;
  await act(async () => {
    fireEvent.click(panel().querySelector("button")!);
  });
}

function row(label: RegExp): HTMLElement | undefined {
  const dt = Array.from(panel().querySelectorAll("dt")).find((el) =>
    label.test(el.textContent ?? "")
  );
  return (dt?.nextElementSibling as HTMLElement | null) ?? undefined;
}

describe("terminal diagnostics — Retry resets the latched init flags", () => {
  it("handleRetry resets xtermCreated/openRan alongside the other retry state", async () => {
    // The runtime race this guards against (a retried init failing before
    // its own term.open() runs, while the panel still shows "yes"/"yes"
    // left over from the prior successful attempt) is real but not
    // reliably reproducible in jsdom without faking React's effect
    // scheduling — term.open() is unconditional and synchronous in the real
    // component, so by the time any assertion can run after a `fireEvent`
    // click, React has already flushed the retried attempt's own effect.
    // Pin the fix at the source level instead: `handleRetry` must reset
    // BOTH flags, not just `error`/`keysReceived`/`keysSent`/`stdinError`.
    // This fails on the pre-fix source (those two lines did not exist) and
    // passes on the fix.
    const source = await import("fs/promises").then((fs) =>
      import("path").then((path) =>
        fs.readFile(
          path.resolve(__dirname, "../../src/components/terminal/LocalTerminalView.tsx"),
          "utf-8"
        )
      )
    );
    const start = source.indexOf("const handleRetry");
    expect(start).toBeGreaterThan(-1);
    const end = source.indexOf("}, []);", start);
    expect(end).toBeGreaterThan(start);
    const handleRetryBody = source.slice(start, end);
    expect(handleRetryBody).toMatch(/setXtermCreated\(false\)/);
    expect(handleRetryBody).toMatch(/setOpenRan\(false\)/);
  });

  it("renders the panel and Retry button through a real failed session, end to end", async () => {
    mockStart.mockRejectedValueOnce("simulated attempt-1 failure");
    render(<LocalTerminalView isWindows={false} />);
    await expand();
    await waitFor(() => expect(row(/pty session:/i)?.textContent).toMatch(/FAILED/i));

    mockStart.mockResolvedValueOnce("session-2");
    const retryButton = await screen.findByRole("button", { name: /retry/i });
    await act(async () => {
      fireEvent.click(retryButton);
    });

    // A healthy retry ends healthy — this is the non-vacuity control: the
    // reset added by the fix is transient, not a permanent "always show NO".
    await waitFor(() => expect(row(/pty session:/i)?.textContent).toMatch(/started/i));
    expect(row(/xterm created:/i)?.textContent).toBe("yes");
    expect(row(/open\(\) ran:/i)?.textContent).toBe("yes");
  });
});

describe("terminal diagnostics — a stale stdin error clears on the next success", () => {
  it("clears 'Last send error' once a subsequent stdin send succeeds", async () => {
    mockStart.mockResolvedValue("session-1");
    mockStdin.mockRejectedValueOnce("simulated rejection");
    render(<LocalTerminalView isWindows={false} />);
    await expand();
    await waitFor(() => expect(row(/pty session:/i)?.textContent).toMatch(/started/i));
    await waitFor(() => expect(onDataHandlers.length).toBeGreaterThan(0));

    await act(async () => {
      onDataHandlers[0]!("x");
      await Promise.resolve();
    });
    await waitFor(() => expect(row(/last send error:/i)).toBeTruthy());

    mockStdin.mockResolvedValueOnce(undefined);
    await act(async () => {
      onDataHandlers[0]!("y");
      await Promise.resolve();
    });
    await waitFor(() => expect(row(/last send error:/i)).toBeUndefined());
  });
});

describe("terminal diagnostics — an absent element is flagged, not just a collapsed one", () => {
  it("formatPixelBox(null, null) is 'element missing', distinct from the 0x0 NOT RENDERING case", () => {
    expect(formatPixelBox(null, null)).toBe("element missing");
    expect(formatPixelBox(0, 0)).toBe("0×0 — NOT RENDERING");
    // Both are failure states, but they must remain textually distinguishable
    // — "element missing" says xterm never built DOM here at all, "0×0 — NOT
    // RENDERING" says it did but collapsed. Conflating the strings would send
    // debugging down the wrong path even though both must render red.
    expect(formatPixelBox(null, null)).not.toBe(formatPixelBox(0, 0));
  });

  it("the panel flags 'xterm screen: element missing' red when xterm never builds DOM in the container", async () => {
    // Deterministically reproduce the "container exists, xterm built nothing
    // inside it" state (rather than racing a real open() that always
    // succeeds in this file's fake): render, then strip the DOM xterm just
    // built and force a re-measure. This is exactly the state a genuinely
    // broken xterm init leaves behind.
    mockStart.mockResolvedValue("session-1");
    render(<LocalTerminalView isWindows={false} />);
    await expand();
    await waitFor(() => expect(row(/xterm screen:/i)?.textContent).not.toMatch(/measuring/));

    const surface = screen.getByTestId("local-terminal-surface");
    surface.innerHTML = "";
    await act(async () => {
      fireEvent.focusIn(document.body);
    });

    await waitFor(() => expect(row(/xterm screen:/i)?.textContent).toBe("element missing"));
    expect(row(/xterm screen:/i)?.getAttribute("class") ?? "").toMatch(/text-red-300/);
  });
});


describe("terminal diagnostics — nothing focused is treated as deaf, same as BODY", () => {
  it("isDeafFocusTag flags the empty tag ('' — activeElement === null), not just BODY", () => {
    expect(isDeafFocusTag("")).toBe(true);
    expect(isDeafFocusTag("BODY")).toBe(true);
    // Non-vacuity: a healthy tag must NOT be flagged, or this guard would
    // pass by flagging everything.
    expect(isDeafFocusTag("TEXTAREA")).toBe(false);
  });
});

describe("terminal diagnostics — a closed PTY session is reported, not left reading 'started' forever", () => {
  it("flips 'PTY session' to CLOSED (and flags it red) when terminal-closed fires", async () => {
    mockStart.mockResolvedValue("session-1");
    render(<LocalTerminalView isWindows={false} />);
    await expand();
    await waitFor(() => expect(row(/pty session:/i)?.textContent).toMatch(/started/i));

    const closedHandler = listenHandlers["terminal-closed-session-1"];
    expect(closedHandler).toBeTruthy();
    await act(async () => {
      closedHandler!({ payload: undefined });
    });

    // Without the fix, this row would still read "started (id session-…)"
    // forever after the shell process actually exited — a screenshot taken
    // at that point would show a healthy session next to a Keys received
    // counter that can never rise again.
    await waitFor(() => expect(row(/pty session:/i)?.textContent).toMatch(/CLOSED/));
    expect(row(/pty session:/i)?.getAttribute("class") ?? "").toMatch(/text-red-300/);
  });
});

describe("terminal diagnostics — key counters do not carry over between distinct xterm instances", () => {
  it("resets keysReceived/keysSent/stdinError at the top of the init effect, not only inside handleRetry", async () => {
    // The init effect (deps: [needsPicker, attempt]) is the ONE place a new
    // xterm instance gets created, and it has two independent entry paths:
    // handleRetry bumping `attempt`, and the Windows shell picker resolving
    // (`needsPicker` flipping). Before this fix, the counter reset lived
    // only in handleRetry, so the picker path could carry keysReceived/
    // keysSent/stdinError over from whatever xterm instance existed before
    // — while listenerCount correctly reset to 0 in startSession, mixing
    // counters from two different sessions. Pinning this at the source
    // level (rather than driving the picker through this file's mocked
    // harness, which does not model Tauri's `@tauri-apps/plugin-os`
    // platform detection) is deliberate: the guard must hold regardless of
    // WHICH entry path re-runs the effect, including ones added later.
    const source = await import("fs/promises").then((fs) =>
      import("path").then((path) =>
        fs.readFile(
          path.resolve(__dirname, "../../src/components/terminal/LocalTerminalView.tsx"),
          "utf-8"
        )
      )
    );
    const effectStart = source.indexOf("if (needsPicker) return");
    expect(effectStart).toBeGreaterThan(-1);
    const termConstructIdx = source.indexOf("new XTerminal", effectStart);
    expect(termConstructIdx).toBeGreaterThan(effectStart);
    const beforeConstruct = source.slice(effectStart, termConstructIdx);
    expect(beforeConstruct).toMatch(/setKeysReceived\(0\)/);
    expect(beforeConstruct).toMatch(/setKeysSent\(0\)/);
    expect(beforeConstruct).toMatch(/setStdinError\(null\)/);
  });
});
