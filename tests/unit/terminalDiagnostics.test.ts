// Copyright (c) 2025 Shaun Arman
// MIT License - see LICENSE file for details

/**
 * Unit guards for the pure half of the terminal diagnostics — the formatting
 * and redaction rules that decide what the on-screen panel is allowed to say.
 *
 * These are deliberately separate from the component test: the redaction rules
 * are a security boundary (the panel is meant to be screenshotted and pasted
 * into a bug report by an end user), so they are pinned independently of any
 * React rendering.
 */

import { describe, it, expect } from "vitest";
import {
  redactSessionId,
  describePtySession,
  formatPixelBox,
  describeActiveElement,
  summarizeListeners,
  type PtySessionStatus,
} from "@/lib/terminalDiagnostics";

describe("redactSessionId", () => {
  it("shows only a short prefix, never the whole capability handle", () => {
    const full = "0193f2a1-7c4e-7a10-9f3b-2f6d5c8e4b21";
    const shown = redactSessionId(full);
    expect(shown).not.toContain(full);
    expect(full.startsWith(shown.replace("…", ""))).toBe(true);
    expect(shown.replace("…", "").length).toBeLessThanOrEqual(8);
  });

  it("never echoes a long id verbatim even if it is not a UUID", () => {
    const secretish = "a".repeat(64);
    expect(redactSessionId(secretish)).not.toBe(secretish);
    expect(redactSessionId(secretish).length).toBeLessThan(secretish.length);
  });

  it("handles an empty id without throwing", () => {
    expect(redactSessionId("")).toBe("(none)");
  });
});

describe("describePtySession", () => {
  const cases: Array<[PtySessionStatus, RegExp]> = [
    [{ kind: "idle" }, /not started/i],
    [{ kind: "starting" }, /starting/i],
    [{ kind: "started", sessionId: "0193f2a1-7c4e" }, /started/i],
    [{ kind: "failed", message: "spawn refused" }, /failed/i],
  ];

  it.each(cases)("describes %j in plain language", (status, pattern) => {
    expect(describePtySession(status)).toMatch(pattern);
  });

  it("includes the redacted id but not the full one when started", () => {
    const full = "0193f2a1-7c4e-7a10-9f3b-2f6d5c8e4b21";
    const text = describePtySession({ kind: "started", sessionId: full });
    expect(text).not.toContain(full);
    expect(text).toContain("0193f2a1");
  });

  it("includes the failure message verbatim so the user can report it", () => {
    expect(describePtySession({ kind: "failed", message: "ENTITLEMENT_REQUIRED:X" })).toContain(
      "ENTITLEMENT_REQUIRED:X"
    );
  });
});

describe("formatPixelBox", () => {
  it("renders real dimensions as WxH", () => {
    expect(formatPixelBox(1024, 657)).toBe("1024×657");
  });

  it("rounds sub-pixel dimensions rather than printing floats", () => {
    expect(formatPixelBox(1023.6, 656.4)).toBe("1024×656");
  });

  // The whole point of the panel: a collapsed box must SHOUT, in words a
  // non-developer can relay, instead of quietly printing "0x0".
  it("flags a zero-height box as not rendering", () => {
    expect(formatPixelBox(1024, 0)).toMatch(/NOT RENDERING/);
  });

  it("flags a zero-width box as not rendering", () => {
    expect(formatPixelBox(0, 657)).toMatch(/NOT RENDERING/);
  });

  it("reports a missing element distinctly from a zero-sized one", () => {
    expect(formatPixelBox(null, null)).toMatch(/missing/i);
    expect(formatPixelBox(null, null)).not.toMatch(/NOT RENDERING/);
  });
});

describe("describeActiveElement", () => {
  it("names the focused element by tag and class", () => {
    const el = document.createElement("textarea");
    el.className = "xterm-helper-textarea";
    expect(describeActiveElement(el)).toBe("TEXTAREA.xterm-helper-textarea");
  });

  it("says so plainly when focus is on the body — the deaf-terminal signature", () => {
    expect(describeActiveElement(document.body)).toMatch(/BODY/);
  });

  it("handles a null active element", () => {
    expect(describeActiveElement(null)).toMatch(/none/i);
  });

  it("does not leak element text content or attribute values", () => {
    const el = document.createElement("input");
    el.className = "secret-field";
    el.value = "hunter2";
    el.setAttribute("data-token", "abc123");
    const text = describeActiveElement(el);
    expect(text).not.toContain("hunter2");
    expect(text).not.toContain("abc123");
  });
});

describe("summarizeListeners", () => {
  it("counts registered PTY event listeners out of the expected three", () => {
    expect(summarizeListeners(3)).toMatch(/3\s*\/\s*3/);
    expect(summarizeListeners(0)).toMatch(/0\s*\/\s*3/);
  });

  it("flags a partial registration as a problem", () => {
    expect(summarizeListeners(1)).toMatch(/not all|incomplete|missing/i);
  });
});
