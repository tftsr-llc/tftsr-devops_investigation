// Copyright (c) 2025 Shaun Arman
// MIT License - see LICENSE file for details

import { useEffect, useState } from "react";
import { ChevronDown, ChevronRight, Stethoscope } from "lucide-react";
import {
  describePtySession,
  formatPixelBox,
  describeActiveElement,
  activeElementTag,
  isDeafFocusTag,
  summarizeListeners,
  EXPECTED_PTY_LISTENERS,
  type PtySessionStatus,
} from "@/lib/terminalDiagnostics";

export interface TerminalDiagnosticsProps {
  /** PTY session lifecycle, including the rejection message on failure. */
  session: PtySessionStatus;
  /** Did `new Terminal(...)` complete? */
  xtermCreated: boolean;
  /** Did `term.open(container)` run? */
  openRan: boolean;
  /** How many of the 3 PTY event listeners registered. */
  listenerCount: number;
  /** The element passed to `term.open()`, measured live. */
  containerRef: React.RefObject<HTMLElement | null>;
  /** Count of `term.onData` events — rises iff xterm sees key events. */
  keysReceived: number;
  /** Count of `sendPtyStdinCmd` calls that resolved. */
  keysSent: number;
  /** Most recent stdin-send rejection, surfaced on screen. */
  stdinError: string | null;
}

interface Measurements {
  container: string;
  screen: string;
  helper: string;
  focus: string;
  /** Machine-readable tag of the focused element, for the deaf-focus check. */
  focusTag: string;
}

const UNKNOWN: Measurements = {
  container: "measuring…",
  screen: "measuring…",
  helper: "measuring…",
  focus: "measuring…",
  focusTag: "",
};

/**
 * Measure the live DOM. Deliberately re-read on a timer rather than computed
 * once: the whole class of bug being chased (a container that is fine at
 * `open()` and collapses later, or focus that is taken and then stolen) is
 * invisible to a single snapshot.
 */
function measure(container: HTMLElement | null): Measurements {
  // Scoped strictly to THIS container. A document-wide fallback here would let
  // one broken terminal instance borrow another mounted instance's DOM (the
  // dock tab and the full-page route can both render a LocalTerminalView at
  // once), printing a healthy box for a genuinely dead terminal — the exact
  // false-healthy state this panel exists to prevent. Absence must mean
  // absence: `container === null` is already handled separately below.
  const scoped = (sel: string) => container?.querySelector(sel) ?? null;

  const box = (el: Element | null) => {
    if (!el) return formatPixelBox(null, null);
    const r = el.getBoundingClientRect();
    return formatPixelBox(r.width, r.height);
  };

  return {
    container: container ? box(container) : formatPixelBox(null, null),
    screen: box(scoped(".xterm-screen")),
    helper: scoped(".xterm-helper-textarea") ? "present" : "MISSING",
    focus: describeActiveElement(document.activeElement),
    focusTag: activeElementTag(document.activeElement),
  };
}

/**
 * A plainly worded, on-screen diagnostics panel for the local terminal.
 *
 * ## Why this is in the product UI and not behind devtools
 *
 * The packaged app had no inspector, so a user-reported input failure could not
 * be diagnosed at all — two fixes were shipped on hypotheses and neither closed
 * the report. This panel makes the app describe its own state to the person
 * looking at it, in language they can relay verbatim.
 *
 * The two fields that matter most are `keys received` and `keyboard focus`:
 * a rising key count localises the fault downstream of xterm (IPC/backend),
 * a stuck count at 0 with `keyboard focus: BODY` localises it upstream
 * (the webview is not delivering key events to xterm's helper textarea).
 *
 * Everything rendered here is a React text node — never
 * `dangerouslySetInnerHTML` — and session ids are truncated before display
 * (see `lib/terminalDiagnostics`), because this panel is designed to be
 * screenshotted into a bug report.
 */
export function TerminalDiagnostics({
  session,
  xtermCreated,
  openRan,
  listenerCount,
  containerRef,
  keysReceived,
  keysSent,
  stdinError,
}: TerminalDiagnosticsProps) {
  // Collapsed by default. Measured in a real browser on the PRODUCTION build:
  // an expanded panel took 190px, cutting the xterm surface to 259px at the
  // app's 960x600 minimum window size — a diagnostics panel that starves the
  // terminal it is diagnosing. The decisive "keys received" counter stays
  // visible in the collapsed one-line strip, so the user can watch the number
  // that matters without opening anything.
  const [open, setOpen] = useState(false);
  const [m, setM] = useState<Measurements>(UNKNOWN);

  useEffect(() => {
    // Bails out of the re-render when nothing actually changed: the interval
    // fires twice a second unconditionally, but the panel only needs to
    // redraw when a measured field differs from what's on screen (functional
    // `setState` updaters let us compare against the CURRENT state without
    // retriggering this effect on every tick).
    const update = () =>
      setM((prev) => {
        const next = measure(containerRef.current);
        const unchanged =
          prev.container === next.container &&
          prev.screen === next.screen &&
          prev.helper === next.helper &&
          prev.focus === next.focus &&
          prev.focusTag === next.focusTag;
        return unchanged ? prev : next;
      });
    update();
    // 500ms is fast enough to watch a focus readout change while typing and
    // slow enough to be free; getBoundingClientRect on two elements is cheap.
    const timer = window.setInterval(update, 500);
    // focusin/out fire for programmatic focus too, so the readout reacts
    // immediately rather than up to half a second late.
    document.addEventListener("focusin", update);
    document.addEventListener("focusout", update);
    return () => {
      window.clearInterval(timer);
      document.removeEventListener("focusin", update);
      document.removeEventListener("focusout", update);
    };
  }, [containerRef]);

  /** A measured box row is bad whether the element collapsed OR was never found at all. */
  const boxIsBad = (box: string) => box.includes("NOT RENDERING") || box === "element missing";

  const rows: Array<[string, string, boolean]> = [
    ["PTY session", describePtySession(session), session.kind === "failed" || session.kind === "closed"],
    ["xterm created", xtermCreated ? "yes" : "NO", !xtermCreated],
    ["open() ran", openRan ? "yes" : "NO", !openRan],
    ["Container", m.container, boxIsBad(m.container)],
    ["xterm screen", m.screen, boxIsBad(m.screen)],
    ["Helper textarea", m.helper, m.helper === "MISSING"],
    ["PTY listeners", summarizeListeners(listenerCount), listenerCount !== EXPECTED_PTY_LISTENERS],
    ["Keyboard focus", m.focus, isDeafFocusTag(m.focusTag)],
    ["Keys received", String(keysReceived), false],
    ["Keys sent to shell", String(keysSent), false],
  ];

  if (stdinError) rows.push(["Last send error", stdinError, true]);

  return (
    <div
      data-testid="local-terminal-diagnostics"
      className="shrink-0 rounded-md border border-slate-700/60 bg-slate-900/60 text-xs"
    >
      <button
        type="button"
        onClick={() => setOpen((o) => !o)}
        aria-expanded={open}
        className="flex w-full items-center gap-2 px-2 py-1.5 text-left text-slate-300 hover:bg-slate-800/60"
      >
        {open ? (
          <ChevronDown className="h-3 w-3 shrink-0" aria-hidden="true" />
        ) : (
          <ChevronRight className="h-3 w-3 shrink-0" aria-hidden="true" />
        )}
        <Stethoscope className="h-3 w-3 shrink-0 text-sky-400" aria-hidden="true" />
        <span className="font-medium">Terminal diagnostics</span>
        <span className="ml-auto font-mono text-slate-400">
          keys received: {keysReceived}
        </span>
      </button>

      {open && (
        <div
          data-testid="local-terminal-diagnostics-body"
          className="max-h-40 overflow-y-auto border-t border-slate-700/60 px-2 py-1.5"
        >
          <p className="mb-1.5 text-slate-400">
            If typing does nothing, watch <span className="font-medium">Keys received</span>{" "}
            while you type. If it stays at 0 the app is not receiving your keystrokes; if it
            rises but nothing appears, the keystrokes are not reaching the shell. Please
            screenshot this panel.
          </p>
          <dl className="grid grid-cols-[auto_1fr] gap-x-3 gap-y-0.5 font-mono">
            {rows.map(([label, value, bad]) => (
              <div key={label} className="col-span-2 grid grid-cols-subgrid">
                <dt className="text-slate-400">{label}:</dt>
                {/* Plain text node — backend-supplied strings must never be
                    interpreted as markup. */}
                <dd className={bad ? "break-words text-red-300" : "break-words text-slate-200"}>
                  {value}
                </dd>
              </div>
            ))}
          </dl>
        </div>
      )}
    </div>
  );
}

export default TerminalDiagnostics;
