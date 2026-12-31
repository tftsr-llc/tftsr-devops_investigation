import { describe, it, expect } from "vitest";
import {
  DOMAINS,
  detectDomain,
  getDomainPrompt,
  nextDomain,
} from "@/lib/domainPrompts";

describe("Forensic domain", () => {
  it("is selectable as a domain", () => {
    expect(DOMAINS.find((d) => d.id === "forensic")?.label).toBe("Forensic");
  });

  it("has a prompt covering evidence handling and the triage framework", () => {
    const prompt = getDomainPrompt("forensic");
    expect(prompt).toContain("digital forensics");
    expect(prompt).toContain("order of volatility");
    expect(prompt).toContain("chain of custody");
    expect(prompt).toContain("INCIDENT RESPONSE METHODOLOGY");
  });

  it("is never entered from wording alone: the user chooses it for the issue", () => {
    expect(detectDomain(["the linux host was not compromised"])).toBe("linux");
    expect(detectDomain(["we suspect malware, start a forensic review"])).not.toBe("forensic");
  });

  it("puts evidence preservation above the generic fix-first guidance", () => {
    const prompt = getDomainPrompt("forensic");
    expect(prompt.indexOf("EVIDENCE PRESERVATION OVERRIDE")).toBeGreaterThan(
      prompt.indexOf("Phase 4"),
    );
    expect(getDomainPrompt("linux")).not.toContain("EVIDENCE PRESERVATION OVERRIDE");
  });

  it("is not left when later messages mention another domain", () => {
    expect(nextDomain("forensic", "linux")).toBe("forensic");
  });

  it("keeps the existing switching behaviour for other domains", () => {
    expect(nextDomain("linux", "network")).toBe("network");
    expect(nextDomain("linux", "general")).toBe("linux");
  });
});
