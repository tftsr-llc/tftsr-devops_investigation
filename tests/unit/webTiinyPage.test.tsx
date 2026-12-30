import { beforeEach, describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import TiinyPage from "@/web/TiinyPage";
import { host } from "@/web/host";
import { useSettingsStore } from "@/stores/settingsStore";

const invoke = vi.hoisted(() => vi.fn());
vi.mock("@/web/core", () => ({ invoke }));
vi.mock("../../src/pages/Settings/Tiiny", () => ({ default: () => <p>device search</p> }));
vi.mock("@/hooks/useEntitlement", () => ({ useEntitlement: () => ({ entitled: true }) }));

const preset = {
  name: "Tiiny",
  provider_type: "tiiny",
  api_url: "http://tiiny-gateway",
  api_key: "",
  model: "default",
};

const model = (name: string, state: string) => ({
  id: `vendor/${name}`,
  name,
  npu_usage: 40,
  state,
  supports_tools: state === "running",
});

function serve(...models: ReturnType<typeof model>[]) {
  invoke.mockImplementation(async (command: string) =>
    command === "get_tiiny_status" ? { npu_used: 48, npu_total: 100, models } : undefined
  );
}

describe("Tiiny page in the web edition", () => {
  beforeEach(() => {
    invoke.mockReset();
    host.tiinyGateway = true;
    useSettingsStore.setState({ ai_providers: [preset], active_provider: "Tiiny" });
  });

  it("lists every downloaded model without searching for a device", async () => {
    serve(model("Qwen", "running"), model("gpt-oss", "downloaded"));
    render(<TiinyPage />);
    expect(await screen.findByText("gpt-oss")).toBeTruthy();
    // "default" means the one loaded model.
    expect(screen.getByText("In use")).toBeTruthy();
    expect(screen.queryByText("device search")).toBeNull();
    expect(invoke).toHaveBeenCalledWith("get_tiiny_status", { providerConfig: preset });
  });

  it("loads a model only after confirming", async () => {
    serve(model("gpt-oss", "downloaded"));
    render(<TiinyPage />);
    fireEvent.click(await screen.findByRole("button", { name: "Load" }));
    expect(invoke).not.toHaveBeenCalledWith("load_tiiny_model", expect.anything());
    fireEvent.click(screen.getByRole("button", { name: "Confirm load" }));
    await waitFor(() =>
      expect(invoke).toHaveBeenCalledWith("load_tiiny_model", {
        providerConfig: preset,
        modelId: "vendor/gpt-oss",
      })
    );
  });

  it("saves the chosen loaded model for chat", async () => {
    serve(model("Qwen", "running"), model("gpt-oss", "running"));
    render(<TiinyPage />);
    fireEvent.click((await screen.findAllByRole("button", { name: "Use for chat" }))[1]);
    const chosen = { ...preset, model: "vendor/gpt-oss", supports_tool_calling: true };
    await waitFor(() =>
      expect(invoke).toHaveBeenCalledWith("save_ai_provider", { provider: chosen })
    );
    expect(useSettingsStore.getState().ai_providers[0]).toEqual(chosen);
  });

  it("says why when the models cannot be read", async () => {
    invoke.mockRejectedValue("The Tiiny is locked.");
    render(<TiinyPage />);
    expect(await screen.findByText("The Tiiny is locked.")).toBeTruthy();
  });

  it("keeps the device search on a host without its own models", () => {
    host.tiinyGateway = false;
    render(<TiinyPage />);
    expect(screen.getByText("device search")).toBeTruthy();
    expect(invoke).not.toHaveBeenCalled();
  });
});
