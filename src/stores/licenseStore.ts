// Copyright (c) 2025 Shaun Arman
// MIT License - see LICENSE file for details

import { create } from "zustand";
import {
  activateLicenseCmd,
  deactivateLicenseCmd,
  importOfflineLicenseCmd,
  licenseStatusCmd,
  type LicenseState,
} from "@/lib/tauriCommands";

interface LicenseStoreState {
  /** `null` until the first successful fetch -- distinct from `Unlicensed`,
   * which is a real, known answer from the backend. */
  licenseState: LicenseState | null;
  isLoading: boolean;
  error: string | null;

  refresh: () => Promise<void>;
  activate: (key: string) => Promise<void>;
  importOffline: (certText: string) => Promise<void>;
  deactivate: () => Promise<void>;
  setLicenseState: (state: LicenseState) => void;
}

/** Not persisted -- license status is server-verified truth, always
 * re-fetched from the backend (`license_status`, which itself is a cheap
 * cached read; see `licensing::commands`) rather than trusted from
 * localStorage across sessions. */
export const useLicenseStore = create<LicenseStoreState>((set) => ({
  licenseState: null,
  isLoading: false,
  error: null,

  refresh: async () => {
    set({ isLoading: true, error: null });
    try {
      const state = await licenseStatusCmd();
      set({ licenseState: state, isLoading: false });
    } catch (err) {
      set({ error: String(err), isLoading: false });
    }
  },

  activate: async (key: string) => {
    set({ isLoading: true, error: null });
    try {
      const state = await activateLicenseCmd(key);
      set({ licenseState: state, isLoading: false });
    } catch (err) {
      set({ error: String(err), isLoading: false });
      throw err;
    }
  },

  importOffline: async (certText: string) => {
    set({ isLoading: true, error: null });
    try {
      const state = await importOfflineLicenseCmd(certText);
      set({ licenseState: state, isLoading: false });
    } catch (err) {
      set({ error: String(err), isLoading: false });
      throw err;
    }
  },

  deactivate: async () => {
    set({ isLoading: true, error: null });
    try {
      await deactivateLicenseCmd();
      set({ licenseState: { type: "Unlicensed" }, isLoading: false });
    } catch (err) {
      set({ error: String(err), isLoading: false });
      throw err;
    }
  },

  setLicenseState: (state: LicenseState) => set({ licenseState: state }),
}));
