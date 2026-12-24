// Copyright (c) 2025 Shaun Arman
// MIT License - see LICENSE file for details

/**
 * Tests for the shared terminal-focus helpers.
 *
 * These are the regression guard for the user-reported bug "the terminal
 * launches now, but I am unable to type anything ... same behaviour when using
 * the shell in kubernetes". Every terminal in the app called `term.open(el)`
 * and wired `term.onData(...)`, but nothing ever gave the xterm instance DOM
 * focus. xterm only receives keystrokes through its internal
 * `textarea.xterm-helper-textarea`; with that textarea unfocused, output still
 * renders (it is written programmatically) while every keypress goes to
 * `document.body` and is dropped. Verified in a real browser against real
 * xterm 5.3: with no `focus()` call, `activeElement` was `BODY` and CDP-typed
 * keys produced ZERO `onData` events; after `term.focus()` the identical keys
 * arrived as `["l","s"]`.
 */

import { describe, it, expect, vi, beforeEach } from "vitest";
import { attachTerminalFocus, focusTerminal } from "@/lib/terminalFocus";

interface FakeTerm {
  focus: ReturnType<typeof vi.fn<() => void>>;
}

function makeTerm(): FakeTerm {
  return { focus: vi.fn<() => void>() };
}

let container: HTMLDivElement;

beforeEach(() => {
  document.body.innerHTML = "";
  container = document.createElement("div");
  document.body.appendChild(container);
});

describe("focusTerminal", () => {
  it("focuses the terminal", () => {
    const term = makeTerm();
    expect(focusTerminal(term)).toBe(true);
    expect(term.focus).toHaveBeenCalledTimes(1);
  });

  it("is a no-op for a null/undefined terminal rather than throwing", () => {
    expect(focusTerminal(null)).toBe(false);
    expect(focusTerminal(undefined)).toBe(false);
  });

  it("swallows errors from a disposed terminal", () => {
    const term = {
      focus: vi.fn(() => {
        throw new Error("terminal has been disposed");
      }),
    };
    expect(() => focusTerminal(term)).not.toThrow();
    expect(focusTerminal(term)).toBe(false);
  });
});

describe("attachTerminalFocus — autofocus on mount", () => {
  it("focuses the terminal immediately so a freshly opened terminal is typable without a click", () => {
    const term = makeTerm();
    attachTerminalFocus(term, container);
    expect(term.focus).toHaveBeenCalledTimes(1);
  });

  it("still autofocuses on mount when the container is null", () => {
    const term = makeTerm();
    expect(() => attachTerminalFocus(term, null)).not.toThrow();
    expect(term.focus).toHaveBeenCalledTimes(1);
  });

  it("returns a callable no-op disposer when the container is null", () => {
    // The null-container branch returns early *before* any listener is
    // registered, so it must still hand back a function: every caller stores
    // this in an effect cleanup and invokes it unconditionally on unmount. If
    // it ever returned undefined, every terminal whose ref had not attached yet
    // would throw "detachFocus is not a function" during teardown.
    const term = makeTerm();
    const dispose = attachTerminalFocus(term, null);

    expect(typeof dispose).toBe("function");
    expect(() => dispose()).not.toThrow();
    // Disposing must not itself take focus, and must be idempotent.
    expect(() => dispose()).not.toThrow();
    expect(term.focus).toHaveBeenCalledTimes(1);
  });
});

describe("attachTerminalFocus — click-to-focus", () => {
  it("refocuses the terminal when the user clicks the terminal body", () => {
    const term = makeTerm();
    attachTerminalFocus(term, container);
    term.focus.mockClear();

    container.dispatchEvent(new MouseEvent("mousedown", { bubbles: true }));

    expect(term.focus).toHaveBeenCalledTimes(1);
  });

  it("refocuses when the click lands on a child of the container (xterm's own canvas/rows)", () => {
    const term = makeTerm();
    const child = document.createElement("div");
    child.className = "xterm-screen";
    container.appendChild(child);
    attachTerminalFocus(term, container);
    term.focus.mockClear();

    child.dispatchEvent(new MouseEvent("mousedown", { bubbles: true }));

    expect(term.focus).toHaveBeenCalledTimes(1);
  });

  it("does NOT steal focus from a real form control inside the container (e.g. a kubeconfig picker)", () => {
    const term = makeTerm();
    const select = document.createElement("select");
    container.appendChild(select);
    attachTerminalFocus(term, container);
    term.focus.mockClear();

    select.dispatchEvent(new MouseEvent("mousedown", { bubbles: true }));

    expect(term.focus).not.toHaveBeenCalled();
  });

  it("stops refocusing once disposed — no focus stealing after unmount", () => {
    const term = makeTerm();
    const dispose = attachTerminalFocus(term, container);
    term.focus.mockClear();

    dispose();
    container.dispatchEvent(new MouseEvent("mousedown", { bubbles: true }));

    expect(term.focus).not.toHaveBeenCalled();
  });
});
