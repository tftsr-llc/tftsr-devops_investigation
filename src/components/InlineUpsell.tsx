// Copyright (c) 2025 Shaun Arman
// MIT License - see LICENSE file for details

import { Lock } from "lucide-react";
import { useEntitlement } from "@/hooks/useEntitlement";
import {
  ENTITLEMENT_META,
  PRICING_URL,
  type EntitlementCode,
} from "@/lib/entitlements";

/**
 * Compact inline upsell strip for a paid capability embedded in an otherwise
 * free surface (e.g. cloud provider forms on the AI Providers page, the MCP
 * servers list). Renders nothing when entitled or when enforcement is off.
 * Cosmetic — the Rust guards reject the underlying commands regardless.
 */
export function InlineUpsell({ code }: { code: EntitlementCode }) {
  const { entitled, loading } = useEntitlement(code);
  if (loading || entitled) return null;
  const meta = ENTITLEMENT_META[code];

  return (
    <div className="flex items-center gap-2 rounded-md border border-amber-200 bg-amber-50 px-3 py-2 text-sm text-amber-900 dark:border-amber-800 dark:bg-amber-900/20 dark:text-amber-100">
      <Lock className="h-4 w-4 shrink-0" />
      <span>
        {meta.name} needs the <span className="font-medium">{meta.tier}</span>{" "}
        plan.
      </span>
      <a
        href={PRICING_URL}
        target="_blank"
        rel="noreferrer"
        className="ml-auto shrink-0 font-medium underline"
      >
        View plans
      </a>
    </div>
  );
}
