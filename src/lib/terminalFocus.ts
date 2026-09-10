// Copyright (c) 2025 Shaun Arman
// MIT License - see LICENSE file for details

/**
 * Shared keyboard-focus plumbing for every xterm-backed terminal in the app.
 *
 * ## Why this module exists
 *
 * xterm.js does not read keystrokes from the document. It renders into a
 * container and places an off-screen `textarea.xterm-helper-textarea` inside
 * it; the browser only routes `keydown`/`beforeinput` to that textarea while it
 * holds DOM focus. `term.open(el)` does NOT focus it.
 *
 * Every terminal in this app therefore looked alive and was completely deaf:
 * output arrives from the backend and is written programmatically via
 * `term.write()` (no focus needed), while `term.onData` — the input half — never
 * fires because the helper textarea never receives a key event. That is exactly
 * the reported bug: "the terminal launches now, but I am unable to type
 * anything ... same behaviour when using the shell in kubernetes".
 *
 * Verified empirically against real @xterm/xterm v6 in a real browser (CDP-dispatched
 * key events, not synthetic jsdom events):
 *   - `term.open(el)` + `term.onData(cb)` and no focus call →
 *     `document.activeElement === BODY`, and typing "ls" produced **zero**
 *     `onData` events.
 *   - After `term.focus()` → `activeElement` is `textarea.xterm-helper-textarea`
 *     and the identical keystrokes arrived as `["l","s"]`.
 *
 * ## Why a shared module rather than a `focus()` call per component
 *
 * Six components mount their own xterm instance. Fixing them one at a time is
 * how this class of bug returns: the seventh terminal is written by copying one
 * that happens to lack the call. Centralising it means "focusable" is a single
 * function every terminal calls, and the unit guards in
 * `tests/unit/terminalFocus.test.ts` pin the behaviour once.
 *
 * ## Focus etiquette
 *
 * Focus is taken only at three moments the user would expect it: on mount, on a
 * click inside the terminal body, and when a hidden terminal becomes the active
 * tab/session. It is deliberately NOT taken on arbitrary re-renders (that would
 * yank the caret out of an unrelated input mid-typing) and not when a click
 * lands on a real form control inside the terminal chrome, such as ShellTab's
 * kubeconfig picker.
 */

/**
 * The only part of xterm's surface this module needs. Keeping it structural
 * (rather than importing `Terminal`) lets the helper work with both the legacy
 * `xterm` and scoped `@xterm/xterm` packages, and keeps the unit tests free of
 * a heavyweight mock.
 */
export interface FocusableTerminal {
  focus(): void;
}

/** Tags that own their own caret/keyboard handling and must keep focus. */
const INTERACTIVE_TAGS = new Set(["INPUT", "TEXTAREA", "SELECT", "BUTTON", "OPTION", "A"]);

/**
 * Focus a terminal, tolerating a missing or already-disposed instance.
 *
 * Returns whether focus was actually requested, which is what makes the
 * behaviour assertable in tests instead of silently best-effort.
 */
export function focusTerminal(term: FocusableTerminal | null | undefined): boolean {
  if (!term || typeof term.focus !== "function") return false;
  try {
    term.focus();
    return true;
  } catch {
    // A disposed terminal throws on focus (e.g. during an unmount race). A
    // failed focus must never break the mount/click path it hangs off.
    return false;
  }
}

/**
 * Should a click on `target` hand focus to the terminal?
 *
 * xterm's own DOM (rows, canvases, and its helper textarea) is fair game — the
 * helper textarea is itself a TEXTAREA, so it is allowed explicitly rather than
 * excluded by tag. Genuine app controls rendered inside the terminal container
 * are not: stealing focus from a `<select>` mid-interaction is worse than the
 * bug being fixed.
 */
function shouldFocusOnClick(target: EventTarget | null): boolean {
  if (!(target instanceof Element)) return true;
  // xterm's own helper textarea / anything inside xterm's rendered tree.
  if (target.closest(".xterm")) return true;
  let node: Element | null = target;
  while (node) {
    if (INTERACTIVE_TAGS.has(node.tagName)) return false;
    if (node.getAttribute("contenteditable") === "true") return false;
    if (node.getAttribute("role") === "combobox" || node.getAttribute("role") === "listbox") {
      return false;
    }
    node = node.parentElement;
  }
  return true;
}

/**
 * Give a freshly opened terminal keyboard focus and keep click-to-focus working
 * for the lifetime of the terminal.
 *
 * Call this once, right after `term.open(...)` and the first `fit()`. Returns a
 * disposer that must run in the effect cleanup so a unmounted terminal can
 * never steal focus back.
 *
 * `container` is the element passed to `term.open()`. `mousedown` is used
 * rather than `click` so focus lands before the browser's own
 * selection/focus handling settles, matching how a native terminal feels.
 */
export function attachTerminalFocus(
  term: FocusableTerminal | null | undefined,
  container: HTMLElement | null | undefined
): () => void {
  // Autofocus on mount: the terminal must be typable without a click.
  focusTerminal(term);

  if (!container) return () => {};

  const onMouseDown = (event: MouseEvent) => {
    if (!shouldFocusOnClick(event.target)) return;
    focusTerminal(term);
  };

  container.addEventListener("mousedown", onMouseDown);

  return () => {
    container.removeEventListener("mousedown", onMouseDown);
  };
}
