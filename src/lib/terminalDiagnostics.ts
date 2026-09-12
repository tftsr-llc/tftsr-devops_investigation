// Copyright (c) 2025 Shaun Arman
// MIT License - see LICENSE file for details

/**
 * On-screen diagnostics for the local terminal — the formatting layer.
 *
 * ## Why this module exists
 *
 * A macOS user reported the local terminal accepting no keyboard input in
 * `v4.0.0-beta.28`. Two rounds of fixes were shipped against that report and
 * neither closed it, for one structural reason: **the packaged app has no
 * devtools**, so every hypothesis was a guess. The user's own screenshot
 * eventually settled half the question — the shell prompt, its colours and a
 * block cursor all render correctly, so xterm construction, `open()`, the
 * container sizing, the stylesheet, the PTY spawn and the
 * `terminal-output-{id}` listener all work. The failure is confined to the
 * **input** path.
 *
 * Guessing further is not acceptable. Instead the app now reports its own state
 * on screen, so the next report is evidence rather than another hypothesis. The
 * two decisive fields are:
 *
 *   - **keys received: N** — a counter incremented in `term.onData`. If it rises
 *     while the user types, xterm IS getting key events and the break is
 *     downstream (`send_pty_stdin` / IPC / backend). If it stays at 0, the
 *     webview is not routing keys into xterm's helper textarea at all.
 *   - **focus: <tag>.<class>** — a live `document.activeElement` readout. The
 *     deaf-terminal signature is `BODY`; the healthy value is
 *     `TEXTAREA.xterm-helper-textarea`.
 *
 * ## Redaction is a requirement, not politeness
 *
 * This panel exists to be screenshotted and pasted into a bug report, so
 * anything it prints is effectively public. A PTY session id is a **capability
 * handle**: `send_pty_stdin`/`resize`/`terminate` accept it directly, so a full
 * id on screen is a writable handle to the user's own shell. Only a short prefix
 * is ever shown — enough to correlate with backend logs, useless as a handle.
 * Likewise `describeActiveElement` reports tag + class only, never `value`,
 * `textContent`, or attributes, because the focused element may be a password
 * field.
 *
 * Every string returned here is rendered as a React text node by the panel —
 * never `dangerouslySetInnerHTML` — so backend-supplied error text cannot
 * become markup.
 */

/** How much of a session id may appear on screen. */
const SESSION_ID_PREFIX_LEN = 8;

/** The three PTY events `LocalTerminalView` subscribes to per session. */
export const EXPECTED_PTY_LISTENERS = 3;

export type PtySessionStatus =
  | { kind: "idle" }
  | { kind: "starting" }
  | { kind: "started"; sessionId: string }
  | { kind: "closed" }
  | { kind: "failed"; message: string };

/**
 * Shorten a PTY session id for display.
 *
 * A session id is a capability: every PTY command takes it as the sole
 * authorisation. Showing all of it in a screenshottable panel would hand a
 * writable handle on the user's shell to anyone who sees the image. A prefix is
 * enough to line the UI up against `tracing` output.
 */
export function redactSessionId(sessionId: string): string {
  if (!sessionId) return "(none)";
  if (sessionId.length <= SESSION_ID_PREFIX_LEN) return `${sessionId}…`;
  return `${sessionId.slice(0, SESSION_ID_PREFIX_LEN)}…`;
}

/**
 * Plain-language status of the PTY session.
 *
 * Worded for a non-developer to read aloud over the phone: "PTY session:
 * started". The failure message is included verbatim — it is the single most
 * useful string in a bug report — and it is the *only* place raw backend text
 * appears.
 */
export function describePtySession(status: PtySessionStatus): string {
  switch (status.kind) {
    case "idle":
      return "not started";
    case "starting":
      return "starting…";
    case "started":
      return `started (id ${redactSessionId(status.sessionId)})`;
    case "closed":
      return "CLOSED — the shell process exited";
    case "failed":
      return `FAILED — ${status.message}`;
  }
}

/**
 * Format a measured element box, shouting when it has collapsed.
 *
 * `null` dimensions mean the element was not found at all, which is a different
 * fault from a found-but-collapsed element: the first says xterm never built
 * its DOM, the second says layout starved it. Conflating them would send the
 * next debugging round down the wrong path.
 */
export function formatPixelBox(width: number | null, height: number | null): string {
  if (width === null || height === null) return "element missing";
  const w = Math.round(width);
  const h = Math.round(height);
  if (w === 0 || h === 0) return `${w}×${h} — NOT RENDERING`;
  return `${w}×${h}`;
}

/**
 * Identify the focused element by tag and class ONLY.
 *
 * Never include `value`, `textContent`, `id`, or arbitrary attributes: the
 * focused element at the moment a user screenshots this panel may be a password
 * or API-key field, and this string is designed to be shared.
 */
export function describeActiveElement(el: Element | null): string {
  if (!el) return "(none)";
  const cls = typeof el.className === "string" ? el.className.trim() : "";
  return cls ? `${el.tagName}.${cls.split(/\s+/).join(".")}` : el.tagName;
}

/**
 * The focused element's tag name alone, as a machine-readable field.
 *
 * Split out from `describeActiveElement` on purpose. The panel flags the
 * deaf-terminal signature — focus sitting on `<body>` instead of xterm's helper
 * textarea — and it used to do that by string-matching the *formatted* value
 * against `"BODY"`. This app toggles a theme class on the root, so the formatted
 * value becomes `BODY.dark` and the equality check silently stopped firing:
 * the panel's primary signal went dark precisely when a user needed it. Any
 * future change to the display format (adding an id, reordering classes,
 * truncating a long class list) would break it again the same way.
 *
 * Matching on this field instead means presentation and logic cannot drift.
 * `""` for "nothing focused" is deliberately NOT a tag, so it can never
 * collide with a real one.
 *
 * Same redaction contract as `describeActiveElement`: tag only, never a value.
 */
export function activeElementTag(el: Element | null): string {
  return el ? el.tagName : "";
}

/**
 * Is the focused element the deaf-terminal signature?
 *
 * `<body>` holding focus means the webview is not routing keys into xterm's
 * helper textarea at all — the upstream half of the reported input bug. This
 * takes the tag field rather than the formatted string so a classed `<body>`
 * (`BODY.dark`) still trips it. Nothing focused at all (`document.activeElement
 * === null`, tag `""`) is at least as strong a signal — there is no element to
 * deliver a keystroke to — so it is flagged too, not just the `BODY` case.
 */
export function isDeafFocusTag(tag: string): boolean {
  return tag === "BODY" || tag === "";
}

/** Report PTY listener registration, flagging a partial wire-up. */
export function summarizeListeners(count: number): string {
  const base = `${count} / ${EXPECTED_PTY_LISTENERS}`;
  return count === EXPECTED_PTY_LISTENERS ? base : `${base} — incomplete`;
}
