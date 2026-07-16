// Copyright (c) 2025 Shaun Arman
// MIT License - see LICENSE file for details

import { useEffect } from "react";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { Link } from "react-router-dom";
import { AlertTriangle, Clock } from "lucide-react";
import { useLicenseStore } from "@/stores/licenseStore";
import type { LicenseState } from "@/lib/tauriCommands";

/**
 * App-wide banner for Grace/Locked license states. Silent for Unlicensed/
 * ValidOnline/ValidOffline -- MIT core features never gate, and a healthy
 * license needs no persistent chrome. Listens for `license://status`,
 * emitted by the backend's revalidation scheduler
 * (`licensing::commands::run_revalidation_tick`) so this updates without a
 * page reload when the scheduler's periodic or startup check completes.
 */
export function LicenseBanner() {
  const licenseState = useLicenseStore((s) => s.licenseState);
  const setLicenseState = useLicenseStore((s) => s.setLicenseState);
  const refresh = useLicenseStore((s) => s.refresh);
  const loadEnforcement = useLicenseStore((s) => s.loadEnforcement);

  useEffect(() => {
    // Both are app-global and fetched once here: the banner is always
    // mounted (App shell), so this is the single startup fetch that also
    // primes the entitlement hooks used by RequireEntitlement/SidebarNav.
    void refresh();
    void loadEnforcement();
  }, [refresh, loadEnforcement]);

  useEffect(() => {
    let unlisten: UnlistenFn | undefined;

    const setupListener = async () => {
      unlisten = await listen<LicenseState>("license://status", (event) => {
        setLicenseState(event.payload);
      });
    };

    void setupListener();

    return () => {
      unlisten?.();
    };
  }, [setLicenseState]);

  if (!licenseState) return null;

  if (licenseState.type === "Grace") {
    return (
      <div className="flex items-center gap-2 bg-amber-50 dark:bg-amber-900/20 border-b border-amber-200 dark:border-amber-800 px-4 py-2 text-sm text-amber-900 dark:text-amber-100">
        <Clock className="h-4 w-4 flex-shrink-0" />
        <span>
          Can't reach the licensing server -- running on a grace period until{" "}
          {licenseState.expires_at}.
        </span>
        <Link to="/settings/license" className="underline font-medium ml-auto flex-shrink-0">
          License settings
        </Link>
      </div>
    );
  }

  if (licenseState.type === "Locked") {
    return (
      <div className="flex items-center gap-2 bg-destructive/15 border-b border-destructive/30 px-4 py-2 text-sm text-destructive">
        <AlertTriangle className="h-4 w-4 flex-shrink-0" />
        <span>License locked: {licenseState.reason}. Paid features are unavailable.</span>
        <Link to="/settings/license" className="underline font-medium ml-auto flex-shrink-0">
          Resolve
        </Link>
      </div>
    );
  }

  return null;
}
