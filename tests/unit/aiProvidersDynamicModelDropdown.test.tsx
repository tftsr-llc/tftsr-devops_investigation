import { describe, it, expect, vi, beforeEach } from "vitest";
import { render, screen, waitFor, fireEvent } from "@testing-library/react";
import AIProviders, { CUSTOM_REST_FORMAT } from "@/pages/Settings/AIProviders";
import * as tauriCommands from "@/lib/tauriCommands";

// Mock Tauri commands
vi.mock("@/lib/tauriCommands", () => ({
  loadAiProvidersCmd: vi.fn(),
  listOllamaModelsCmd: vi.fn(),
  listProviderModelsCmd: vi.fn(),
  saveAiProviderCmd: vi.fn(),
  deleteAiProviderCmd: vi.fn(),
  testProviderConnectionCmd: vi.fn(),
  detectToolCallingSupportCmd: vi.fn(),
}));

// Mock Zustand store
vi.mock("@/stores/settingsStore", () => ({
  useSettingsStore: () => ({
    ai_providers: [],
    active_provider: null,
    addProvider: vi.fn(),
    updateProvider: vi.fn(),
    removeProvider: vi.fn(),
    setActiveProvider: vi.fn(),
    setProviders: vi.fn(),
  }),
}));

// Mock entitlement hook so the InlineUpsell path doesn't block rendering
vi.mock("@/hooks/useEntitlement", () => ({
  useEntitlement: () => ({ entitled: true }),
}));

function openAddForm() {
  const addButton = screen.getByRole("button", { name: /add provider/i });
  fireEvent.click(addButton);
}

describe("AIProviders - Dynamic model dropdown", () => {
  beforeEach(() => {
    // vi.resetAllMocks() (not clearAllMocks) — clearAllMocks only wipes call
    // history, not installed mockResolvedValue/mockRejectedValue
    // implementations, so a rejection set up in one test (e.g. the discovery
    // failure case) would otherwise leak into the next test and surface as
    // a confusing unhandled-rejection warning instead of a clear failure.
    vi.resetAllMocks();
    vi.mocked(tauriCommands.loadAiProvidersCmd).mockResolvedValue([]);
    vi.mocked(tauriCommands.listOllamaModelsCmd).mockResolvedValue([]);
    // Benign default so any test that doesn't explicitly set up
    // listProviderModelsCmd starts from a known, non-rejected state.
    vi.mocked(tauriCommands.listProviderModelsCmd).mockResolvedValue([]);
  });

  it("does NOT call listProviderModelsCmd when no API key is set yet", async () => {
    render(<AIProviders />);
    openAddForm();

    await waitFor(() => {
      expect(screen.getByText(/^type$/i)).toBeInTheDocument();
    });

    expect(tauriCommands.listProviderModelsCmd).not.toHaveBeenCalled();
  });

  it("fetches the live model list once an API key is present for OpenAI", async () => {
    vi.mocked(tauriCommands.listProviderModelsCmd).mockResolvedValue([
      "gpt-4o",
      "gpt-4o-mini",
      "gpt-4-turbo",
    ]);

    render(<AIProviders />);
    openAddForm();

    const apiKeyInput = await screen.findByPlaceholderText(/sk-/i);
    fireEvent.change(apiKeyInput, { target: { value: "sk-test-key" } });

    const refreshButton = await screen.findByRole("button", { name: /refresh models/i });
    fireEvent.click(refreshButton);

    await waitFor(() => {
      expect(tauriCommands.listProviderModelsCmd).toHaveBeenCalled();
    });

    // Open the (now populated) model dropdown to reveal the live options.
    const modelTrigger = await screen.findByText("Select a model...");
    fireEvent.click(modelTrigger);

    // The live list should now render as selectable options.
    await waitFor(() => {
      expect(screen.getByText("gpt-4o")).toBeInTheDocument();
    });
  });

  it("falls back to free-text entry when the provider has no discovery endpoint", async () => {
    vi.mocked(tauriCommands.listProviderModelsCmd).mockRejectedValue(
      new Error("Dynamic model discovery is not supported for the 'custom_rest' API format")
    );

    render(<AIProviders />);
    openAddForm();

    // Switch to Custom -> Custom REST, which must keep its own curated
    // hardcoded dropdown untouched (never routed through the dynamic path).
    const typeTrigger = screen.getByText("OpenAI", { selector: "span" });
    fireEvent.click(typeTrigger);
    const customOption = await screen.findByText(/^custom$/i);
    fireEvent.mouseDown(customOption);

    await waitFor(() => {
      expect(screen.getByText("API Format")).toBeInTheDocument();
    });

    // listProviderModelsCmd should never be invoked for Custom REST format —
    // it has no discovery endpoint and its curated list is out of scope.
    const apiFormatTrigger = screen.getByText("OpenAI Compatible", { selector: "span" });
    fireEvent.click(apiFormatTrigger);
    const customRestOption = await screen.findByText(/^custom rest$/i);
    fireEvent.mouseDown(customRestOption);

    await waitFor(() => {
      expect(screen.getByText(/select a model/i)).toBeInTheDocument();
    });

    expect(tauriCommands.listProviderModelsCmd).not.toHaveBeenCalled();
  });

  it("falls back to free-text entry when dynamic lookup fails for an eligible provider", async () => {
    vi.mocked(tauriCommands.listProviderModelsCmd).mockRejectedValue(
      new Error("network error")
    );

    render(<AIProviders />);
    openAddForm();

    const apiKeyInput = await screen.findByPlaceholderText(/sk-/i);
    fireEvent.change(apiKeyInput, { target: { value: "sk-test-key" } });

    const refreshButton = await screen.findByRole("button", { name: /refresh models/i });
    fireEvent.click(refreshButton);

    await waitFor(() => {
      expect(tauriCommands.listProviderModelsCmd).toHaveBeenCalled();
    });

    // Free-text model input should still be present/usable as a fallback.
    await waitFor(() => {
      expect(screen.getByPlaceholderText("gpt-4o")).toBeInTheDocument();
    });
  });

  it("exposes Gemini and Mistral as selectable provider types", async () => {
    render(<AIProviders />);
    openAddForm();

    const typeTrigger = screen.getByText("OpenAI", { selector: "span" });
    fireEvent.click(typeTrigger);

    expect(await screen.findByText(/google gemini/i)).toBeInTheDocument();
    expect(screen.getByText(/mistral ai/i)).toBeInTheDocument();
  });

  it("CUSTOM_REST_FORMAT constant is unchanged (regression guard)", () => {
    expect(CUSTOM_REST_FORMAT).toBe("custom_rest");
  });
});
