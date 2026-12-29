import { describe, it, expect, vi } from "vitest";
import { render, screen, fireEvent } from "@testing-library/react";
import { MemoryRouter } from "react-router-dom";
import AIProviders from "@/pages/Settings/AIProviders";
import { useSettingsStore } from "@/stores/settingsStore";

vi.mock("@/lib/tauriCommands", () => ({
  loadAiProvidersCmd: vi.fn().mockResolvedValue([]),
  listOllamaModelsCmd: vi.fn().mockResolvedValue([]),
  saveAiProviderCmd: vi.fn(),
  deleteAiProviderCmd: vi.fn(),
  testProviderConnectionCmd: vi.fn(),
  listProviderModelsCmd: vi.fn(),
  detectToolCallingSupportCmd: vi.fn(),
}));

vi.mock("@/hooks/useEntitlement", () => ({
  useEntitlement: () => ({ entitled: false }),
}));

describe("AI Providers with a Tiiny provider", () => {
  it("sends the user to the Tiiny page instead of offering a second setup form", () => {
    useSettingsStore.setState({
      ai_providers: [
        {
          name: "Tiiny",
          provider_type: "tiiny",
          api_url: "http://192.168.50.2",
          api_key: "sk-test",
          model: "openai/gpt-oss-20b",
          device_id: "device-a",
        },
      ],
    });
    render(
      <MemoryRouter>
        <AIProviders />
      </MemoryRouter>
    );

    fireEvent.click(screen.getByRole("button", { name: /edit/i }));

    expect(screen.getByRole("link", { name: /settings > tiiny/i })).toHaveAttribute(
      "href",
      "/settings/tiiny"
    );
    expect(screen.queryByRole("button", { name: /^save$/i })).not.toBeInTheDocument();
    expect(screen.queryByText(/cloud ai providers/i)).not.toBeInTheDocument();
  });
});
