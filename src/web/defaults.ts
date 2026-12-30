/** Settings the web edition applies on a host that provides its own models. */

import { useSettingsStore } from "@/stores/settingsStore";
import type { ProviderConfig } from "@/lib/tauriCommands";
import { invoke } from "./core";

/** Saved in the database, which the app reloads its providers from. */
export async function presetDeviceModels(): Promise<void> {
  const saved = await invoke<ProviderConfig[]>("load_ai_providers");
  if (saved.some((p) => p.provider_type === "tiiny")) return;
  // The server supplies the real address and key, so neither is stored here.
  await invoke("save_ai_provider", {
    provider: {
      name: "Tiiny",
      provider_type: "tiiny",
      api_url: "http://tiiny-gateway",
      api_key: "",
      model: "default",
    } satisfies ProviderConfig,
  });
  useSettingsStore.getState().setActiveProvider("Tiiny");
}
