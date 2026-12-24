// Copyright (c) 2025 Shaun Arman
// MIT License - see LICENSE file for details

import { SquareTerminal } from "lucide-react";
import { LocalTerminalView } from "@/components/terminal/LocalTerminalView";

/**
 * `Tools > Terminal` — a full-page, PTY-backed shell on the user's own machine.
 *
 * Deliberately **not** wrapped in `RequireEntitlement`, and its nav entry
 * carries no `entitlement` code. A generic OS terminal is unlicensed by design:
 * the Rust guard (`require_for_pty_session` with `SessionType::LocalTerminal`)
 * explicitly permits it without the KUBERNETES entitlement, and gating the page
 * while the backend allows the session would be an inconsistency, not a
 * control. The k8s-scoped session types (Exec/Attach/Shell) stay gated.
 *
 * All terminal wiring is in the shared `LocalTerminalView`, which the
 * bottom-dock `LocalTerminalTab` also renders — one implementation, two
 * surfaces.
 */
export function TerminalPage() {
  return (
    <div className="flex h-full min-h-0 flex-col bg-background" data-testid="terminal-page">
      <div className="flex shrink-0 items-center gap-2 border-b px-4 py-3">
        <SquareTerminal className="h-5 w-5 text-muted-foreground" aria-hidden="true" />
        <div>
          <h1 className="text-lg font-semibold leading-tight text-foreground">Terminal</h1>
          <p className="text-xs text-muted-foreground">
            A shell on this machine. Not scoped to any cluster or connection.
          </p>
        </div>
      </div>
      <div className="min-h-0 flex-1">
        <LocalTerminalView />
      </div>
    </div>
  );
}

export default TerminalPage;
