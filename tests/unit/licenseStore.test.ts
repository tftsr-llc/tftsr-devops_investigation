import { describe, it, expect, beforeEach, vi } from "vitest";
import { invoke } from "@tauri-apps/api/core";
import { useLicenseStore } from "@/stores/licenseStore";

vi.mock("@tauri-apps/api/core");

const mockInvoke = invoke as unknown as ReturnType<typeof vi.fn>;

describe("useLicenseStore", () => {
  beforeEach(() => {
    mockInvoke.mockReset();
    useLicenseStore.setState({ licenseState: null, isLoading: false, error: null });
  });

  it("starts with no license state known", () => {
    const state = useLicenseStore.getState();
    expect(state.licenseState).toBeNull();
    expect(state.isLoading).toBe(false);
    expect(state.error).toBeNull();
  });

  it("refresh() populates licenseState from license_status", async () => {
    mockInvoke.mockResolvedValueOnce({ type: "Unlicensed" });

    await useLicenseStore.getState().refresh();

    expect(mockInvoke).toHaveBeenCalledWith("license_status");
    expect(useLicenseStore.getState().licenseState).toEqual({ type: "Unlicensed" });
    expect(useLicenseStore.getState().isLoading).toBe(false);
  });

  it("refresh() surfaces an error without throwing", async () => {
    mockInvoke.mockRejectedValueOnce(new Error("backend unreachable"));

    await useLicenseStore.getState().refresh();

    expect(useLicenseStore.getState().error).toContain("backend unreachable");
    expect(useLicenseStore.getState().isLoading).toBe(false);
  });

  it("activate() calls activate_license with the key and stores the result", async () => {
    mockInvoke.mockResolvedValueOnce({
      type: "ValidOnline",
      entitlements: ["PRO"],
      machines_used: 1,
      machines_max: 3,
    });

    await useLicenseStore.getState().activate("TRCAA-KEY-1");

    expect(mockInvoke).toHaveBeenCalledWith("activate_license", { key: "TRCAA-KEY-1" });
    const state = useLicenseStore.getState().licenseState;
    expect(state).toEqual({
      type: "ValidOnline",
      entitlements: ["PRO"],
      machines_used: 1,
      machines_max: 3,
    });
  });

  it("activate() rethrows so the caller (e.g. a form) can show its own error", async () => {
    mockInvoke.mockRejectedValueOnce(new Error("invalid key"));

    await expect(useLicenseStore.getState().activate("bad-key")).rejects.toThrow("invalid key");
    expect(useLicenseStore.getState().error).toContain("invalid key");
  });

  it("importOffline() calls import_offline_license with certText and stores the result", async () => {
    mockInvoke.mockResolvedValueOnce({
      type: "ValidOffline",
      entitlements: ["PRO"],
      expiry: null,
    });

    await useLicenseStore.getState().importOffline("-----BEGIN LICENSE FILE-----...");

    expect(mockInvoke).toHaveBeenCalledWith("import_offline_license", {
      certText: "-----BEGIN LICENSE FILE-----...",
    });
    expect(useLicenseStore.getState().licenseState).toEqual({
      type: "ValidOffline",
      entitlements: ["PRO"],
      expiry: null,
    });
  });

  it("deactivate() calls deactivate_license and resets to Unlicensed", async () => {
    useLicenseStore.setState({
      licenseState: { type: "ValidOnline", entitlements: ["PRO"], machines_used: 1, machines_max: 3 },
    });
    mockInvoke.mockResolvedValueOnce(undefined);

    await useLicenseStore.getState().deactivate();

    expect(mockInvoke).toHaveBeenCalledWith("deactivate_license");
    expect(useLicenseStore.getState().licenseState).toEqual({ type: "Unlicensed" });
  });

  it("setLicenseState() directly updates state (used by the license://status event listener)", () => {
    useLicenseStore.getState().setLicenseState({ type: "Locked", reason: "grace expired" });
    expect(useLicenseStore.getState().licenseState).toEqual({
      type: "Locked",
      reason: "grace expired",
    });
  });
});
