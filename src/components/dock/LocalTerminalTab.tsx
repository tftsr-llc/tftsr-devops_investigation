// Copyright (c) 2025 Shaun Arman
// MIT License - see LICENSE file for details

import React, { useEffect, useRef, useState } from "react";
import { Terminal as XTerminal, type ITerminalOptions, type IDisposable } from "xterm";
import { FitAddon } from "xterm-addon-fit";
import { WebLinksAddon } from "xterm-addon-web-links";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import {
  startLocalTerminalSessionCmd,
  sendPtyStdinCmd,
  resizePtySessionCmd,
  terminatePtySessionCmd,
  type WindowsShellChoice,
} from "@/lib/tauriCommands";
import { detectIsWindows } from "@/lib/platform";

export interface LocalTerminalTabData {
  cwd?: string;
}

interface LocalTerminalTabProps {
  data?: LocalTerminalTabData;
  /** Injectable for tests; defaults to the real platform detection. */
  isWindows?: boolean;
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
 * counterpart to `ShellTab`. No KUBECONFIG is exported and no entitlement
 * is required (see `start_local_terminal_session` in
 * `src-tauri/src/commands/shell.rs` for the full justification).
 *
 * On Windows, the user must explicitly pick Command Prompt or PowerShell
 * before the session starts — this is a real UI choice, not silent
 * auto-detection. On Linux/macOS the session starts immediately using the
 * user's login shell (`$SHELL`, falling back to `/bin/bash`).
 */
export function LocalTerminalTab({ data, isWindows }: LocalTerminalTabProps) {
  const terminalRef = useRef<HTMLDivElement>(null);
  const xtermRef = useRef<XTerminal | null>(null);
  const fitAddonRef = useRef<FitAddon | null>(null);
  const sessionIdRef = useRef<string | null>(null);
  const [error, setError] = useState<string | null>(null);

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

        unlistenOutputRef.current = await listen<number[]>(
          `terminal-output-${sid}`,
          (event) => term.write(new Uint8Array(event.payload))
        );
        unlistenClosedRef.current = await listen(`terminal-closed-${sid}`, () => {
          term.write("\r\n\x1b[1;31m[Session closed]\x1b[0m\r\n");
        });
        unlistenErrorRef.current = await listen<string>(`terminal-error-${sid}`, (event) => {
          term.write(`\r\n\x1b[1;31m[Error: ${event.payload}]\x1b[0m\r\n`);
        });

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
          sendPtyStdinCmd(sid, input).catch((err) => {
            term.write(`\r\n\x1b[31mError sending input: ${err}\x1b[0m\r\n`);
          });
        });
        onResizeDisposableRef.current = term.onResize((size) => {
          resizePtySessionCmd(sid, size.rows, size.cols).catch((err) => {
            console.error("Failed to resize PTY:", err);
          });
        });
      } catch (err) {
        if (cancelledRef.current) return;
        const msg = err instanceof Error ? err.message : String(err);
        setError(msg);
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

    const term = new XTerminal(XTERM_OPTIONS);
    const fitAddon = new FitAddon();
    const webLinksAddon = new WebLinksAddon();

    term.loadAddon(fitAddon);
    term.loadAddon(webLinksAddon);
    term.open(terminalRef.current);

    try {
      fitAddon.fit();
    } catch {
      // Ignore first-frame race
    }

    xtermRef.current = term;
    fitAddonRef.current = fitAddon;

    const cancelledRef = { current: false };
    startSession(term, windowsDetected ? shellChoice ?? undefined : undefined, cancelledRef);

    return () => {
      cancelledRef.current = true;
      unlistenOutputRef.current?.();
      unlistenClosedRef.current?.();
      unlistenErrorRef.current?.();
      onDataDisposableRef.current?.dispose();
      onResizeDisposableRef.current?.dispose();
      if (sessionIdRef.current) {
        terminatePtySessionCmd(sessionIdRef.current).catch(console.error);
      }
      term.dispose();
      fitAddon.dispose();
      webLinksAddon.dispose();
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [needsPicker]);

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
    <div className="h-full w-full flex flex-col p-2 gap-2" data-testid="local-terminal-tab">
      {error && (
        <div className="px-2 py-1 bg-red-900/30 text-red-400 text-xs rounded shrink-0">
          {error}
        </div>
      )}
      <div ref={terminalRef} className="flex-1 overflow-hidden bg-slate-950 rounded" />
    </div>
  );
}
