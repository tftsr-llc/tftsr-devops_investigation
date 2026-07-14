// Copyright (c) 2025 Shaun Arman
// MIT License - see LICENSE file for details

import type { ReactNode } from "react";
import { useEntitlement } from "@/hooks/useEntitlement";
import type { EntitlementCode } from "@/lib/entitlements";
import { LockedFeature } from "@/components/LockedFeature";

/**
 * Route/section wrapper: renders `children` when the license carries `code`,
 * otherwise the [`LockedFeature`] upsell. NOT a security boundary — the Rust
 * guards are authoritative; this only spares the user from hitting a wall of
 * `ENTITLEMENT_REQUIRED` errors. Renders nothing while the license state is
 * still resolving so the panel never flashes on load.
 */
export function RequireEntitlement({
  code,
  children,
}: {
  code: EntitlementCode;
  children: ReactNode;
}) {
  const { entitled, loading } = useEntitlement(code);

  if (loading) return null;
  if (!entitled) return <LockedFeature code={code} />;
  return <>{children}</>;
}
