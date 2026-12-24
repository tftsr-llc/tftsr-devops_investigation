import { describe, it, expect, afterEach } from "vitest";
import { detectIsWindows } from "@/lib/platform";

const originalPlatform = window.navigator.platform;
const originalUserAgent = window.navigator.userAgent;

function setNavigator(platform: string, userAgent: string) {
  Object.defineProperty(window.navigator, "platform", {
    value: platform,
    configurable: true,
  });
  Object.defineProperty(window.navigator, "userAgent", {
    value: userAgent,
    configurable: true,
  });
}

describe("detectIsWindows", () => {
  afterEach(() => {
    setNavigator(originalPlatform, originalUserAgent);
  });

  it("returns true when navigator.platform reports Win32", () => {
    setNavigator("Win32", "Mozilla/5.0 (Windows NT 10.0; Win64; x64)");
    expect(detectIsWindows()).toBe(true);
  });

  it("returns true when navigator.platform reports Win64", () => {
    setNavigator("Win64", "Mozilla/5.0 (Windows NT 10.0; Win64; x64)");
    expect(detectIsWindows()).toBe(true);
  });

  it("returns false on macOS", () => {
    setNavigator("MacIntel", "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7)");
    expect(detectIsWindows()).toBe(false);
  });

  it("returns false on Linux", () => {
    setNavigator("Linux x86_64", "Mozilla/5.0 (X11; Linux x86_64)");
    expect(detectIsWindows()).toBe(false);
  });

  it("falls back to userAgent when platform is empty/unrecognized", () => {
    setNavigator("", "Mozilla/5.0 (Windows NT 10.0; Win64; x64)");
    expect(detectIsWindows()).toBe(true);
  });
});
