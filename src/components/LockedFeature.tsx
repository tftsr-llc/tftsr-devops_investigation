// Copyright (c) 2025 Shaun Arman
// MIT License - see LICENSE file for details

import { Link } from "react-router-dom";
import { Lock, KeyRound, ExternalLink } from "lucide-react";
import {
  ENTITLEMENT_META,
  PRICING_URL,
  type EntitlementCode,
} from "@/lib/entitlements";

/**
 * Upsell panel shown in place of a paid feature the current license doesn't
 * cover. Purely an affordance -- the Rust guards reject the underlying
 * commands regardless. Names the feature, the tier that unlocks it, links to
 * pricing, and offers to enter a license key.
 */
export function LockedFeature({ code }: { code: EntitlementCode }) {
  const meta = ENTITLEMENT_META[code];

  return (
    <div className="flex h-full min-h-[60vh] items-center justify-center p-8">
      <div className="max-w-md rounded-lg border border-border bg-card/60 p-8 text-center">
        <div className="mx-auto mb-4 flex h-12 w-12 items-center justify-center rounded-full bg-accent/10">
          <Lock className="h-6 w-6 text-accent" />
        </div>
        <h2 className="text-lg font-semibold">{meta.name} is a paid feature</h2>
        <p className="mt-2 text-sm text-muted-foreground">
          Unlock {meta.name} with the{" "}
          <span className="font-medium text-foreground">{meta.tier}</span> plan.
          Your free troubleshooting, RCA, and post-mortem tools stay fully
          available.
        </p>
        <div className="mt-6 flex flex-col gap-2">
          <a
            href={PRICING_URL}
            target="_blank"
            rel="noreferrer"
            className="inline-flex items-center justify-center gap-2 rounded-md bg-accent px-4 py-2 text-sm font-medium text-accent-foreground hover:bg-accent/90"
          >
            View plans
            <ExternalLink className="h-4 w-4" />
          </a>
          <Link
            to="/settings/license"
            className="inline-flex items-center justify-center gap-2 rounded-md border border-border px-4 py-2 text-sm font-medium hover:bg-muted"
          >
            <KeyRound className="h-4 w-4" />
            Enter a license key
          </Link>
        </div>
      </div>
    </div>
  );
}
