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

  it("can go back when the model restates an earlier Why explicitly", () => {
    const r = parseWhyResponse("**Why 3 of 5:** Why did the pool leak?\nYou are right, revisiting.", 5);
    expect(r.level).toBe(3);
    expect(r.question).toBe("Why 3: Why did the pool leak?");
    expect(parseWhyResponse("**Why 3 of 5:** x", 5).revised).toBe(true);
  });

  it("after a root cause, rewinds only when the user said it was wrong", () => {
    const reply = "**Why 2 of 5:** Why?\nrevisit";
    expect(parseWhyResponse(reply, 6, "thanks").level).toBe(6);
    expect(parseWhyResponse(reply, 6, "That is wrong, the pod is fine").level).toBe(2);
  });

  it("does not treat 'of 5' inside the question as the explicit form", () => {
    expect(parseWhyResponse("Why 2: rollout of 5 replicas failed", 5).level).toBe(5);
  });

  it("does not rewind on a recap list or after a root-cause line", () => {
    expect(parseWhyResponse("- Why 1: recap", 3).level).toBe(3);
    const r = parseWhyResponse("Root cause identified: x\n- Why 1 of 5: disk full", 5);
    expect(r.level).toBe(6);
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
