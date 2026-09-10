import React, { useEffect, useRef, useState } from "react";
import { Terminal as XTerminal, type ITerminalOptions, type IDisposable } from "@xterm/xterm";
import { FitAddon } from "@xterm/addon-fit";
import { WebLinksAddon } from "@xterm/addon-web-links";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import {
  startPtyShellSessionCmd,
  sendPtyStdinCmd,
  resizePtySessionCmd,
  terminatePtySessionCmd,
  listKubeconfigsCmd,
  type KubeconfigInfo,
} from "@/lib/tauriCommands";
import { Select, SelectTrigger, SelectValue, SelectContent, SelectItem } from "@/components/ui";
import { attachTerminalFocus } from "@/lib/terminalFocus";

export interface ShellTabData {
  kubeconfigId?: string;
}

interface ShellTabProps {
  data: ShellTabData;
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
 * Real, PTY-backed generic shell in the bottom dock — KUBECONFIG is
 * pre-exported (via the backend's active/named kubeconfig resolution), so
 * kubectl commands typed here work without the user exporting anything
 * themselves. Unlike the pod-scoped `kubectl exec`/`attach` sessions, this
 * is a plain interactive shell on the local machine.
 */
export function ShellTab({ data }: ShellTabProps) {
  const terminalRef = useRef<HTMLDivElement>(null);
  const xtermRef = useRef<XTerminal | null>(null);
  const fitAddonRef = useRef<FitAddon | null>(null);
  const sessionIdRef = useRef<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [kubeconfigs, setKubeconfigs] = useState<KubeconfigInfo[]>([]);
  const [selectedKubeconfigId, setSelectedKubeconfigId] = useState(data.kubeconfigId ?? "");

  const unlistenOutputRef = useRef<UnlistenFn | null>(null);
  const unlistenClosedRef = useRef<UnlistenFn | null>(null);
  const unlistenErrorRef = useRef<UnlistenFn | null>(null);
  const onDataDisposableRef = useRef<IDisposable | null>(null);
  const onResizeDisposableRef = useRef<IDisposable | null>(null);

  // Populate the kubeconfig picker. An empty selection means "default/active",
  // which the backend already resolves — no need to pre-resolve it here.
  useEffect(() => {
    listKubeconfigsCmd()
      .then(setKubeconfigs)
      .catch(() => {
        // No saved kubeconfigs, or the query failed — the shell still
        // starts, just without KUBECONFIG pre-exported.
      });
  }, []);

  const startSession = React.useCallback(async (term: XTerminal, kubeconfigId: string) => {
    setError(null);
    try {
      term.reset();
      term.write("\r\n\x1b[1;32mStarting shell...\x1b[0m\r\n");

      const sid = await startPtyShellSessionCmd(kubeconfigId || undefined);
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

      // Dispose any listeners from a previous session on this same terminal
      // instance (kubeconfig switch) before registering fresh ones — xterm
      // doesn't replace `onData`/`onResize` handlers, it stacks them.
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
      const msg = err instanceof Error ? err.message : String(err);
      setError(msg);
      term.write(`\r\n\x1b[1;31mFailed to start session: ${msg}\x1b[0m\r\n`);
    }
  }, []);

  // Initialize the terminal once and start the first session.
  useEffect(() => {
    if (!terminalRef.current) return;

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

    // Autofocus + click-to-focus. Without this xterm's helper textarea never
    // holds focus, so output renders but no keystroke is ever delivered.
    const detachFocus = attachTerminalFocus(term, terminalRef.current);

    startSession(term, selectedKubeconfigId);

    return () => {
      detachFocus();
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
    // Kubeconfig switching is handled explicitly by handleKubeconfigChange
    // below (restarting the session on the same terminal instance), not by
    // re-running this mount effect.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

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

  const handleKubeconfigChange = async (id: string) => {
    setSelectedKubeconfigId(id);
    const term = xtermRef.current;
    if (!term) return;

    // Null out after invoking — if startSession throws before these get
    // reassigned, the unmount cleanup would otherwise call these same
    // already-consumed unlisten handles a second time.
    unlistenOutputRef.current?.();
    unlistenOutputRef.current = null;
    unlistenClosedRef.current?.();
    unlistenClosedRef.current = null;
    unlistenErrorRef.current?.();
    unlistenErrorRef.current = null;
    if (sessionIdRef.current) {
      terminatePtySessionCmd(sessionIdRef.current).catch(console.error);
      sessionIdRef.current = null;
    }

    await startSession(term, id);
  };

  return (
    <div className="h-full w-full flex flex-col p-2 gap-2" data-testid="shell-tab">
      {kubeconfigs.length > 0 && (
        <div className="flex items-center gap-2 shrink-0">
          <span className="text-xs text-muted-foreground">Kubeconfig:</span>
          <Select value={selectedKubeconfigId} onValueChange={handleKubeconfigChange}>
            <SelectTrigger className="h-7 w-48 text-xs">
              <SelectValue placeholder="Default / active" />
            </SelectTrigger>
            <SelectContent>
              {kubeconfigs.map((k) => (
                <SelectItem key={k.id} value={k.id}>
                  {k.name}
                  {k.is_active ? " (active)" : ""}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
        </div>
      )}

      {error && (
        <div className="px-2 py-1 bg-red-900/30 text-red-400 text-xs rounded shrink-0">
          {error}
        </div>
      )}

      <div
        ref={terminalRef}
        data-testid="shell-tab-surface"
        className="flex-1 overflow-hidden bg-slate-950 rounded"
      />
    </div>
  );
}
