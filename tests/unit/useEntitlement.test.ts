import { describe, it, expect } from "vitest";
import { isEntitled } from "@/hooks/useEntitlement";
import { ENTITLEMENTS } from "@/lib/entitlements";
import type { LicenseState } from "@/lib/tauriCommands";

const withKube = (type: "ValidOnline" | "ValidOffline" | "Grace"): LicenseState => {
  const entitlements = [ENTITLEMENTS.KUBERNETES];
  switch (type) {
    case "ValidOnline":
      return { type, entitlements, machines_used: 1, machines_max: 3 };
    case "ValidOffline":
      return { type, entitlements, expiry: null };
    case "Grace":
      return { type, entitlements, expires_at: "2026-12-31T00:00:00Z" };
  }
};

describe("isEntitled", () => {
  it("unlocks everything when enforcement is off (dev build)", () => {
    for (const state of [null, { type: "Unlicensed" } as LicenseState, withKube("ValidOnline")]) {
      expect(isEntitled(state, ENTITLEMENTS.PROXMOX, false)).toBe(true);
    }
  });

  it("allows a present code across all valid states (Grace equals Valid)", () => {
    for (const t of ["ValidOnline", "ValidOffline", "Grace"] as const) {
      expect(isEntitled(withKube(t), ENTITLEMENTS.KUBERNETES, true)).toBe(true);
    }
  });

  it("denies a missing code across all valid states", () => {
    for (const t of ["ValidOnline", "ValidOffline", "Grace"] as const) {
      expect(isEntitled(withKube(t), ENTITLEMENTS.PROXMOX, true)).toBe(false);
    }
  });

  it("denies everything when Unlicensed or Locked", () => {
    const states: LicenseState[] = [
      { type: "Unlicensed" },
      { type: "Locked", reason: "grace expired" },
    ];
    for (const state of states) {
      for (const code of Object.values(ENTITLEMENTS)) {
        expect(isEntitled(state, code, true)).toBe(false);
      }
    }
  });

  it("denies when state is still null but enforcement is on (fail closed)", () => {
    expect(isEntitled(null, ENTITLEMENTS.DB_GUI, true)).toBe(false);
  });
});
