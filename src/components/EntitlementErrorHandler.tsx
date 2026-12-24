// Copyright (c) 2025 Shaun Arman
// MIT License - see LICENSE file for details

import { useEffect } from "react";
import { useNavigate } from "react-router-dom";
import { toast } from "sonner";
import { setEntitlementErrorHandler } from "@/lib/invoke";
import { ENTITLEMENT_META, type EntitlementCode } from "@/lib/entitlements";

/**
 * App-wide safety net: any backend `ENTITLEMENT_REQUIRED:<CODE>` error (a paid
 * command reached without gating) surfaces a toast and routes to license
 * settings. The route wrappers should catch most surfaces first; this covers
 * anything they miss. Renders nothing. Must live inside the Router.
 */
export function EntitlementErrorHandler() {
  const navigate = useNavigate();

  useEffect(() => {
    return setEntitlementErrorHandler((code) => {
      const meta = ENTITLEMENT_META[code as EntitlementCode];
      const name = meta ? meta.name : code;
      toast.error(`${name} requires a paid plan`, {
        description: "Enter a license key or view plans in License settings.",
        action: {
          label: "License",
          onClick: () => navigate("/settings/license"),
        },
      });
    });
  }, [navigate]);

  return null;
}
