import { beforeEach, describe, expect, it, vi } from "vitest";
import { presetDeviceModels } from "@/web/defaults";
import { useSettingsStore } from "@/stores/settingsStore";

const invoke = vi.hoisted(() => vi.fn());
vi.mock("@/web/core", () => ({ invoke }));

describe("Tiiny defaults in the web edition", () => {
  beforeEach(() => {
    invoke.mockReset();
    useSettingsStore.setState({ ai_providers: [], active_provider: undefined });
  });

  it("saves the device's models as the active provider on first run", async () => {
    invoke.mockResolvedValueOnce([]).mockResolvedValueOnce(undefined);
    await presetDeviceModels();
    expect(invoke).toHaveBeenLastCalledWith("save_ai_provider", {
      provider: expect.objectContaining({ provider_type: "tiiny", model: "default", api_key: "" }),
    });
    expect(useSettingsStore.getState().active_provider).toBe("Tiiny");
  });

  it("selects the saved provider in a browser that has none", async () => {
    invoke.mockResolvedValueOnce([{ name: "Tiiny", provider_type: "tiiny" }]);
    await presetDeviceModels();
    expect(useSettingsStore.getState().active_provider).toBe("Tiiny");
    expect(invoke).toHaveBeenCalledTimes(1);
  });

  it("leaves an existing setup alone", async () => {
    invoke.mockResolvedValueOnce([{ name: "Mine", provider_type: "tiiny" }]);
    useSettingsStore.setState({ active_provider: "Other" });
    await presetDeviceModels();
    expect(useSettingsStore.getState().active_provider).toBe("Other");
    expect(invoke).toHaveBeenCalledTimes(1);
  });
});
