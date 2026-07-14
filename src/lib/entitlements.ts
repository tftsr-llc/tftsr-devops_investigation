// Copyright (c) 2025 Shaun Arman
// MIT License - see LICENSE file for details

/** Entitlement codes — must match the Rust `Entitlement::code()`
 * (src-tauri/src/licensing/guard.rs) and the Keygen catalog byte-for-byte. */
export const ENTITLEMENTS = {
  PROXMOX: "PROXMOX",
  KUBERNETES: "KUBERNETES",
  DB_GUI: "DB_GUI",
  REMOTE_DESKTOP: "REMOTE_DESKTOP",
  CLOUD_AI: "CLOUD_AI",
  AGENTIC: "AGENTIC",
  INTEGRATIONS: "INTEGRATIONS",
  AUDIT: "AUDIT",
  TEAM_AUDIT: "TEAM_AUDIT",
  AUDIT_OFFLOAD: "AUDIT_OFFLOAD",
} as const;

export type EntitlementCode = (typeof ENTITLEMENTS)[keyof typeof ENTITLEMENTS];

/** UX metadata for the locked-feature upsell — the tier that unlocks each
 * code and a human name. Which codes a license actually carries is decided
 * server-side; this is only for the "what do I buy" message. */
export const ENTITLEMENT_META: Record<
  EntitlementCode,
  { name: string; tier: string }
> = {
  PROXMOX: { name: "Proxmox management", tier: "Pro" },
  KUBERNETES: { name: "Kubernetes", tier: "Pro" },
  DB_GUI: { name: "Database tooling", tier: "Pro" },
  REMOTE_DESKTOP: { name: "Remote desktop", tier: "Pro" },
  CLOUD_AI: { name: "Cloud AI providers", tier: "Pro" },
  AGENTIC: { name: "Agentic tool-calling", tier: "Pro" },
  INTEGRATIONS: { name: "Integrations", tier: "Pro" },
  AUDIT: { name: "Audit log view & export", tier: "Pro" },
  TEAM_AUDIT: { name: "Shared team audit trail", tier: "Team" },
  AUDIT_OFFLOAD: { name: "Audit offload to PostgreSQL", tier: "Enterprise" },
};

/** Public pricing page — the upsell CTA target. */
export const PRICING_URL = "https://trcaa.tftsr.com/pricing";
