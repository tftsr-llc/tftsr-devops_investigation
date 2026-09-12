// Copyright (c) 2025 Shaun Arman
// MIT License - see LICENSE file for details

import React, { useEffect, useRef, useState, useCallback } from "react";
import { Terminal as XTerminal, type ITerminalOptions, type IDisposable } from "@xterm/xterm";
import { FitAddon } from "@xterm/addon-fit";
import { WebLinksAddon } from "@xterm/addon-web-links";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { AlertTriangle, RotateCw } from "lucide-react";
import {
  startLocalTerminalSessionCmd,
  sendPtyStdinCmd,
  resizePtySessionCmd,
  terminatePtySessionCmd,
  type WindowsShellChoice,
} from "@/lib/tauriCommands";
import { detectIsWindows } from "@/lib/platform";
import { attachTerminalFocus } from "@/lib/terminalFocus";
import { TerminalDiagnostics } from "@/components/terminal/TerminalDiagnostics";
import type { PtySessionStatus } from "@/lib/terminalDiagnostics";

export interface LocalTerminalViewData {
  cwd?: string;
}

export interface LocalTerminalViewProps {
  data?: LocalTerminalViewData;
  /** Injectable for tests; defaults to the real platform detection. */
  isWindows?: boolean;
  /** Extra classes for the outer container (the page wants a border, the dock doesn't). */
  className?: string;
}

const XTERM_OPTIONS: ITerminalOptions = {
  cursorBlink: true,
  theme: {
    background: "#0f172a",
    foreground: "#4ade80",
    cursor: "#4ade80",
  },
  fontFamily: '"JetBrains Mono", "Fira Code", monospace',
  fontSize: 13,
  convertEol: true,
};

/**
 * Real, PTY-backed **local machine** terminal — the non-Kubernetes-scoped
 * counterpart to `ShellTab`. No KUBECONFIG is exported and no entitlement is
 * required (see `start_local_terminal_session` in
 * `src-tauri/src/commands/shell.rs` for the full justification).
 *
 * This is the ONE implementation of the xterm + PTY plumbing for the local
 * terminal. Both surfaces render it:
 *   - `components/dock/LocalTerminalTab` — the bottom-dock tab
 *   - `pages/Terminal/TerminalPage`     — the full-page Tools > Terminal route
 * Do not fork this wiring for a third surface; pass props instead.
 *
 * On Windows the user must explicitly pick Command Prompt or PowerShell before
 * the session starts — a real UI choice, not silent auto-detection, and a
 * closed set of two allowlisted tokens (`"cmd"` / `"powershell"`) so no
 * free-form shell string can ever reach the PTY spawn path. The backend
 * revalidates against its own allowlist regardless. On Linux/macOS the session
 * starts immediately using the user's login shell (`$SHELL`, falling back to
 * `/bin/bash`).
 */
export function LocalTerminalView({ data, isWindows, className }: LocalTerminalViewProps) {
  const terminalRef = useRef<HTMLDivElement>(null);
  const xtermRef = useRef<XTerminal | null>(null);
  const fitAddonRef = useRef<FitAddon | null>(null);
  const sessionIdRef = useRef<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  // ── On-screen diagnostics state ────────────────────────────────────────────
  //
  // The packaged app has no devtools, so these are the only way to learn what
  // the terminal is actually doing on the user's machine. `keysReceived` is the
  // decisive one: it rises iff xterm's `onData` fires, which splits "the
  // webview never delivers keys to xterm" from "keys arrive but the backend
  // rejects them". See components/terminal/TerminalDiagnostics.
  const [session, setSession] = useState<PtySessionStatus>({ kind: "idle" });
  const [xtermCreated, setXtermCreated] = useState(false);
  const [openRan, setOpenRan] = useState(false);
  const [listenerCount, setListenerCount] = useState(0);
  const [keysReceived, setKeysReceived] = useState(0);
  const [keysSent, setKeysSent] = useState(0);
  const [stdinError, setStdinError] = useState<string | null>(null);

  // Bumping this remounts the terminal effect, which is exactly what "Retry"
  // needs to do: tear the old xterm down and start a fresh session.
  const [attempt, setAttempt] = useState(0);

  // Windows requires an explicit user choice before the session starts;
  // on other platforms there's nothing to pick — start immediately.
  const windowsDetected = isWindows ?? detectIsWindows();
  const [shellChoice, setShellChoice] = useState<WindowsShellChoice | null>(null);
  const needsPicker = windowsDetected && shellChoice === null;

  const unlistenOutputRef = useRef<UnlistenFn | null>(null);
  const unlistenClosedRef = useRef<UnlistenFn | null>(null);
  const unlistenErrorRef = useRef<UnlistenFn | null>(null);
  const onDataDisposableRef = useRef<IDisposable | null>(null);
  const onResizeDisposableRef = useRef<IDisposable | null>(null);

  const startSession = React.useCallback(
    async (
      term: XTerminal,
      choice: WindowsShellChoice | undefined,
      cancelledRef: { current: boolean }
    ) => {
      setError(null);
      setSession({ kind: "starting" });
      setListenerCount(0);
      setStdinError(null);
      try {
        term.reset();
        term.write("\r\n\x1b[1;32mStarting local terminal...\x1b[0m\r\n");

        const sid = await startLocalTerminalSessionCmd(choice, data?.cwd);

        // The component may have unmounted (or this effect re-run) while
        // startLocalTerminalSessionCmd was pending. If so, the cleanup
        // function already ran with sessionIdRef.current still null and
        // every unlisten*Ref still null, so it tore down nothing -- the
        // spawned shell/PTY process would otherwise leak forever, and
        // registering listeners below would attach them to an
        // already-disposed terminal. Bail out immediately and terminate
        // the now-orphaned session instead (WARNING #4 in the PR review).
        if (cancelledRef.current) {
          terminatePtySessionCmd(sid).catch(console.error);
          return;
        }

        sessionIdRef.current = sid;
        setSession({ kind: "started", sessionId: sid });

        unlistenOutputRef.current = await listen<number[]>(
          `terminal-output-${sid}`,
          (event) => term.write(new Uint8Array(event.payload))
        );
        setListenerCount((n) => n + 1);
        unlistenClosedRef.current = await listen(`terminal-closed-${sid}`, () => {
          term.write("\r\n\x1b[1;31m[Session closed]\x1b[0m\r\n");
          // Without this, `session` stays { kind: "started" } forever after
          // the PTY actually exits — a screenshot taken after the shell died
          // would show a healthy "started" session next to a `Keys received`
          // counter that will never rise again, the exact false-healthy
          // reading class this panel exists to eliminate.
          setSession({ kind: "closed" });
        });
        setListenerCount((n) => n + 1);
        unlistenErrorRef.current = await listen<string>(`terminal-error-${sid}`, (event) => {
          term.write(`\r\n\x1b[1;31m[Error: ${event.payload}]\x1b[0m\r\n`);
        });
        setListenerCount((n) => n + 1);

        // The awaits above (listen registrations) are themselves further
        // opportunities for the component to have unmounted in the
        // meantime -- re-check and unwind everything just registered
        // before wiring up input/resize handlers on a disposed terminal.
        if (cancelledRef.current) {
          unlistenOutputRef.current?.();
          unlistenClosedRef.current?.();
          unlistenErrorRef.current?.();
          terminatePtySessionCmd(sid).catch(console.error);
          return;
        }

        onDataDisposableRef.current?.dispose();
        onResizeDisposableRef.current?.dispose();

        onDataDisposableRef.current = term.onData((input) => {
          // The counter is the single most diagnostic number in the app: it
          // rises iff the webview delivered a key event to xterm's helper
          // textarea. Increment BEFORE the async send so a failing IPC call
          // cannot hide the fact that the key arrived.
          setKeysReceived((n) => n + 1);
          sendPtyStdinCmd(sid, input)
            .then(() => {
              setKeysSent((n) => n + 1);
              // Clear a stale rejection once sends succeed again. Otherwise
              // a single transient failure stays printed for the life of the
              // session next to a healthy, rising `Keys sent` — the panel
              // exists to be screenshotted, so a stale error next to a
              // healthy counter invites exactly the wrong diagnosis.
              setStdinError(null);
            })
            .catch((err) => {
              const msg = err instanceof Error ? err.message : String(err);
              // Writing into the xterm canvas alone was not observable in
              // practice — the user reported no error text at all — so the
              // message also lands in the diagnostics panel.
              setStdinError(msg);
              term.write(`\r\n\x1b[31mError sending input: ${msg}\x1b[0m\r\n`);
            });
        });
        onResizeDisposableRef.current = term.onResize((size) => {
          resizePtySessionCmd(sid, size.rows, size.cols).catch((err) => {
            console.error("Failed to resize PTY:", err);
          });
        });
      } catch (err) {
        if (cancelledRef.current) return;
        // Tauri's invoke rejects with the bare String from Rust's Err(String),
        // not an Error instance, so String(err) is the common path here.
        const msg = err instanceof Error ? err.message : String(err);
        setError(msg);
        setSession({ kind: "failed", message: msg });
        term.write(`\r\n\x1b[1;31mFailed to start session: ${msg}\x1b[0m\r\n`);
      }
    },
    [data]
  );

  // Initialize the terminal once. On non-Windows (or once a Windows shell
  // choice has been made) start the session immediately.
  useEffect(() => {
    if (!terminalRef.current) return;
    if (needsPicker) return; // Wait for the user to pick a shell first.

    // Zero the per-session counters here, not just in handleRetry: this
    // effect also re-runs when the Windows shell picker resolves
    // (needsPicker flips false->true->false), which is a second entry path
    // into a fresh xterm instance that handleRetry never sees. Without this,
    // keysReceived/keysSent/stdinError from a PRIOR instance would carry
    // over into a brand new one while listenerCount correctly resets to 0 —
    // the panel would then mix counters from two different sessions.
    setKeysReceived(0);
    setKeysSent(0);
    setStdinError(null);

    const term = new XTerminal(XTERM_OPTIONS);
    setXtermCreated(true);
    const fitAddon = new FitAddon();
    const webLinksAddon = new WebLinksAddon();

    term.loadAddon(fitAddon);
    term.loadAddon(webLinksAddon);
    term.open(terminalRef.current);
    setOpenRan(true);

    try {
      fitAddon.fit();
    } catch {
      // Ignore first-frame race
    }

    xtermRef.current = term;
    fitAddonRef.current = fitAddon;

    // xterm only receives keystrokes while its internal helper textarea holds
    // DOM focus, and `open()` does not focus it. Without this the terminal
    // renders output and silently drops every keypress — the reported
    // "I can't type anything" bug. Also wires click-to-focus.
    const detachFocus = attachTerminalFocus(term, terminalRef.current);

    const cancelledRef = { current: false };
    startSession(term, windowsDetected ? shellChoice ?? undefined : undefined, cancelledRef);

    // Re-fit on CONTAINER resize, not just window resize. The window handler
    // below misses every container-only change: the diagnostics panel
    // expanding/collapsing, the bottom dock opening, the sidebar collapsing.
    //
    // HONESTY NOTE: this is a defensible correctness improvement, NOT a
    // demonstrated fix for the reported input bug. It could not be exercised in
    // the headless Chromium available here — that browser reports
    // `document.visibilityState === "hidden"` and consequently never runs
    // `requestAnimationFrame` or `ResizeObserver` callbacks at all (verified:
    // a plain 100px→400px div resize produced 0 observer callbacks). What IS
    // demonstrated in a real browser against the production build is that the
    // window-resize-only path leaves xterm laid out for its `open()`-time size:
    // shrinking the container from 303px to 150px left `.xterm-screen` at
    // 300px, and calling `fit()` by hand then corrected it to 150px. So the
    // gap being closed is real; only the observer's delivery is unverified
    // here. The unit guards in tests/unit/terminalContainerResize.test.tsx pin
    // the wiring structurally.
    let resizeObserver: ResizeObserver | null = null;
    if (typeof ResizeObserver !== "undefined" && terminalRef.current) {
      resizeObserver = new ResizeObserver(() => {
        try {
          fitAddon.fit();
        } catch {
          // A fit against a transiently 0-sized box throws; the next
          // observation will settle it.
        }
      });
      resizeObserver.observe(terminalRef.current);
    }

    return () => {
      cancelledRef.current = true;
      resizeObserver?.disconnect();
      detachFocus();
      unlistenOutputRef.current?.();
      unlistenClosedRef.current?.();
      unlistenErrorRef.current?.();
      onDataDisposableRef.current?.dispose();
      onResizeDisposableRef.current?.dispose();
      if (sessionIdRef.current) {
        terminatePtySessionCmd(sessionIdRef.current).catch(console.error);
      }
      sessionIdRef.current = null;
      term.dispose();
      fitAddon.dispose();
      webLinksAddon.dispose();
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [needsPicker, attempt]);

  useEffect(() => {
    const handleResize = () => {
      try {
        fitAddonRef.current?.fit();
      } catch {
        // Ignore
      }
    };
    window.addEventListener("resize", handleResize);
    return () => window.removeEventListener("resize", handleResize);
  }, []);

  const handleRetry = useCallback(() => {
    setError(null);
    setKeysReceived(0);
    setKeysSent(0);
    setStdinError(null);
    // Latched by the FIRST successful init and never reset until now: a
    // retried init that fails before/at term.open() would otherwise leave
    // the panel reporting "xterm created: yes / open() ran: yes" from the
    // previous attempt — a false-healthy reading of exactly the kind this
    // PR exists to eliminate.
    setXtermCreated(false);
    setOpenRan(false);
    setAttempt((n) => n + 1);
  }, []);

  if (needsPicker) {
    return (
      <div
        className="h-full w-full flex flex-col items-center justify-center gap-4 p-6"
        data-testid="local-terminal-shell-picker"
      >
        <p className="text-sm text-muted-foreground">
          Choose which shell to open for this local terminal:
        </p>
        <div className="flex items-center gap-3">
          <button
            type="button"
            onClick={() => setShellChoice("cmd")}
            className="px-4 py-2 rounded-md border text-sm hover:bg-accent transition-colors"
          >
            Command Prompt
          </button>
          <button
            type="button"
            onClick={() => setShellChoice("powershell")}
            className="px-4 py-2 rounded-md border text-sm hover:bg-accent transition-colors"
          >
            PowerShell
          </button>
        </div>
      </div>
    );
  }

  return (
    <div
      className={`h-full w-full flex flex-col p-2 gap-2 min-h-0 ${className ?? ""}`}
      data-testid="local-terminal-view"
    >
      {/* A failed session start used to be effectively invisible: the only
          feedback was an ANSI write into the xterm canvas plus a low-contrast
          one-line strip, which is what made the reported bug read as "nothing
          happens at all". Failure is now an assertive alert with a retry. */}
      {error && (
        <div
          role="alert"
          aria-live="assertive"
          data-testid="local-terminal-error"
          className="shrink-0 flex items-start gap-3 rounded-md border border-red-500/50 bg-red-950/40 px-3 py-2 text-sm text-red-200"
        >
          <AlertTriangle className="mt-0.5 h-4 w-4 shrink-0 text-red-400" aria-hidden="true" />
          <div className="min-w-0 flex-1">
            <p className="font-semibold text-red-100">Failed to start local terminal</p>
            {/* Plain text node — never dangerouslySetInnerHTML; the message
                originates from a backend error string. */}
            <p className="mt-0.5 break-words font-mono text-xs text-red-300">{error}</p>
          </div>
          <button
            type="button"
            onClick={handleRetry}
            className="shrink-0 inline-flex items-center gap-1.5 rounded border border-red-400/60 px-2 py-1 text-xs font-medium text-red-100 hover:bg-red-900/60 transition-colors"
          >
            <RotateCw className="h-3 w-3" aria-hidden="true" />
            Retry
          </button>
        </div>
      )}
      <div
        ref={terminalRef}
        data-testid="local-terminal-surface"
        className="flex-1 min-h-0 overflow-hidden bg-slate-950 rounded"
      />
      {/* The app has to describe its own state: the packaged build has no
          devtools, so without this panel a user-reported input failure is
          undiagnosable and every "fix" is a guess. See
          components/terminal/TerminalDiagnostics for the full rationale. */}
      <TerminalDiagnostics
        session={session}
        xtermCreated={xtermCreated}
        openRan={openRan}
        listenerCount={listenerCount}
        containerRef={terminalRef}
        keysReceived={keysReceived}
        keysSent={keysSent}
        stdinError={stdinError}
      />
    </div>
  );
}
