// Copyright (c) 2025 Shaun Arman
// MIT License - see LICENSE file for details

import { useLicenseStore } from "@/stores/licenseStore";
import type { LicenseState } from "@/lib/tauriCommands";
import type { EntitlementCode } from "@/lib/entitlements";

/** Pure decision — mirrors the Rust `guard::require_with`. Grace equals Valid
 * (the 72h soft landing). `enforced === false` (dev / --no-default-features
 * builds) unlocks everything. Exported for unit testing without a store. */
export function isEntitled(
  state: LicenseState | null,
  code: EntitlementCode,
  enforced: boolean,
): boolean {
  if (!enforced) return true;
  if (!state) return false;
  switch (state.type) {
    case "ValidOnline":
    case "ValidOffline":
    case "Grace":
      return state.entitlements.includes(code);
    case "Unlicensed":
    case "Locked":
      return false;
  }
}

export interface EntitlementResult {
  entitled: boolean;
  licenseState: LicenseState | null;
  /** Still resolving the license state or the enforcement flag. Consumers
   * should avoid flashing a lock panel while true. */
  loading: boolean;
}

/** UX affordance over the authoritative Rust guards. Never a security
 * boundary — the backend rejects unentitled commands regardless. Treats an
 * unresolved enforcement flag as enforced (fail closed), so paid UI never
 * flashes open on a slow fetch. */
export function useEntitlement(code: EntitlementCode): EntitlementResult {
  const licenseState = useLicenseStore((s) => s.licenseState);
  const enforcementEnabled = useLicenseStore((s) => s.enforcementEnabled);

  // Unknown enforcement (null) → treat as enforced.
  const enforced = enforcementEnabled !== false;
  const loading = enforcementEnabled === null || (enforced && licenseState === null);

  return {
    entitled: isEntitled(licenseState, code, enforced),
    licenseState,
    loading,
  };
}
