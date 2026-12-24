import { describe, it, expect, beforeEach } from "vitest";
import { render, screen } from "@testing-library/react";
import { MemoryRouter } from "react-router-dom";
import { RequireEntitlement } from "@/components/RequireEntitlement";
import { ENTITLEMENTS } from "@/lib/entitlements";
import { useLicenseStore } from "@/stores/licenseStore";
import type { LicenseState } from "@/lib/tauriCommands";

function setStore(licenseState: LicenseState | null, enforcementEnabled: boolean | null) {
  useLicenseStore.setState({ licenseState, enforcementEnabled });
}

const child = <div>SECRET CONTENT</div>;

function renderGate() {
  return render(
    <MemoryRouter>
      <RequireEntitlement code={ENTITLEMENTS.PROXMOX}>{child}</RequireEntitlement>
    </MemoryRouter>,
  );
}

describe("RequireEntitlement", () => {
  beforeEach(() => {
    setStore(null, true);
  });

  it("renders children when the license carries the code", () => {
    setStore(
      { type: "ValidOnline", entitlements: [ENTITLEMENTS.PROXMOX], machines_used: 1, machines_max: 1 },
      true,
    );
    renderGate();
    expect(screen.getByText("SECRET CONTENT")).toBeTruthy();
  });

  it("renders the locked panel when the code is missing", () => {
    setStore({ type: "Unlicensed" }, true);
    renderGate();
    expect(screen.queryByText("SECRET CONTENT")).toBeNull();
    expect(screen.getByText(/paid feature/i)).toBeTruthy();
    expect(screen.getByText(/Enter a license key/i)).toBeTruthy();
  });

  it("renders children when enforcement is off (dev build)", () => {
    setStore({ type: "Unlicensed" }, false);
    renderGate();
    expect(screen.getByText("SECRET CONTENT")).toBeTruthy();
  });

  it("renders nothing while the enforcement flag is still loading", () => {
    setStore(null, null);
    const { container } = renderGate();
    expect(screen.queryByText("SECRET CONTENT")).toBeNull();
    expect(screen.queryByText(/paid feature/i)).toBeNull();
    expect(container.textContent).toBe("");
  });

  it("treats Grace as entitled (72h soft landing)", () => {
    setStore(
      { type: "Grace", entitlements: [ENTITLEMENTS.PROXMOX], expires_at: "2026-12-31T00:00:00Z" },
      true,
    );
    renderGate();
    expect(screen.getByText("SECRET CONTENT")).toBeTruthy();
  });
});
