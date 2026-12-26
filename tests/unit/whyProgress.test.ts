import { describe, it, expect } from "vitest";
import { parseWhyResponse } from "@/lib/whyProgress";

describe("parseWhyResponse", () => {
  it("reads an explicit Why N header and its question", () => {
    const r = parseWhyResponse("**Why 2 of 5:** Why did the socket not exist?\n\nEvidence...", 1);
    expect(r.level).toBe(2);
    expect(r.question).toBe("Why 2: Why did the socket not exist?");
    expect(r.rootCause).toBe(false);
  });

  it("ignores a header that skips ahead", () => {
    const r = parseWhyResponse("## Why 5\nBecause...", 1);
    expect(r.level).toBe(1);
    expect(r.question).toBeNull();
  });

  it("never moves backwards on a recap", () => {
    const r = parseWhyResponse("Root cause identified: x\n- Why 1: disk full", 5);
    expect(r.level).toBe(6);
    expect(parseWhyResponse("- Why 1: recap", 3).level).toBe(3);
    expect(parseWhyResponse("Why 5: more", 6).level).toBe(6);
  });

  it("takes the Why 5 header and root cause from the same reply", () => {
    const r = parseWhyResponse("**Why 5 of 5:** Why?\nBecause.\nRoot cause identified: race", 4);
    expect(r.stepLevel).toBe(5);
    expect(r.question).toBe("Why 5: Why?");
    expect(r.rootCause).toBe(true);
  });

  it("is not quadratic on blank-line floods", () => {
    const t = Date.now();
    parseWhyResponse("\n".repeat(80000), 1);
    expect(Date.now() - t).toBeLessThan(500);
  });

  it("ignores a negated root cause mention", () => {
    expect(parseWhyResponse("The root cause has not been identified yet.", 5).rootCause).toBe(false);
  });

  it("ignores 'why 5' mentioned mid-sentence", () => {
    const r = parseWhyResponse("We will get to why 5 later.", 1);
    expect(r.level).toBe(1);
    expect(r.question).toBeNull();
  });

  it("does not accept a root cause before Why 5", () => {
    const r = parseWhyResponse("Root cause identified: a race condition.", 1);
    expect(r.rootCause).toBe(false);
    expect(r.level).toBe(1);
  });

  it("accepts a root cause once Why 5 has been reached", () => {
    const r = parseWhyResponse("Root cause identified: a startup race.", 5);
    expect(r.rootCause).toBe(true);
    expect(r.level).toBe(6);
  });

  it("keeps the level when there is no marker", () => {
    expect(parseWhyResponse("Let me check the logs.", 3).level).toBe(3);
  });
});
