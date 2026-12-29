import { describe, it, expect, vi, beforeEach } from "vitest";
import { act, render, screen, waitFor, fireEvent } from "@testing-library/react";
import Tiiny from "@/pages/Settings/Tiiny";
import * as commands from "@/lib/tauriCommands";
import { useSettingsStore } from "@/stores/settingsStore";

vi.mock("@/lib/tauriCommands", () => ({
  discoverTiinyCmd: vi.fn(),
  identifyTiinyCmd: vi.fn(),
  getTiinyStatusCmd: vi.fn(),
  loadTiinyModelCmd: vi.fn(),
  unloadTiinyModelCmd: vi.fn(),
  saveAiProviderCmd: vi.fn(),
}));

vi.mock("@/hooks/useEntitlement", () => ({
  useEntitlement: () => ({ entitled: false }),
}));

const device = {
  address: "192.168.50.2",
  device_id: "device-a",
  device_name: "Desk Tiiny",
  serial_number: "TNYM000000000000001",
  link: "usb",
};

const status = {
  device,
  npu_total: 100,
  npu_used: 27,
  models: [
    { id: "openai/gpt-oss-20b", name: "gpt-oss-20b", npu_usage: 27, state: "running", supports_tools: true },
    { id: "Qwen/Qwen3.6-35B-A3B", name: "Qwen3.6", npu_usage: 47, state: "downloaded", supports_tools: false },
  ],
};

async function connect(key = "sk-test") {
  fireEvent.click(screen.getByRole("button", { name: /find tiiny/i }));
  fireEvent.click(await screen.findByRole("button", { name: /use this device/i }));
  fireEvent.change(screen.getByLabelText(/api key/i), { target: { value: key } });
  fireEvent.click(screen.getByRole("button", { name: /^connect$/i }));
  await screen.findByText("gpt-oss-20b");
}

describe("Settings > Tiiny", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    useSettingsStore.setState({ ai_providers: [], active_provider: undefined });
    vi.mocked(commands.discoverTiinyCmd).mockResolvedValue([device]);
    vi.mocked(commands.getTiinyStatusCmd).mockResolvedValue(status);
    vi.mocked(commands.loadTiinyModelCmd).mockResolvedValue(undefined);
    vi.mocked(commands.unloadTiinyModelCmd).mockResolvedValue(undefined);
    vi.mocked(commands.saveAiProviderCmd).mockResolvedValue(undefined);
  });

  it("sends no key until a device is confirmed", async () => {
    render(<Tiiny />);
    expect(screen.getByRole("button", { name: /^connect$/i })).toBeDisabled();

    await connect();

    expect(commands.getTiinyStatusCmd).toHaveBeenCalledWith(
      expect.objectContaining({
        provider_type: "tiiny",
        api_url: "http://192.168.50.2",
        device_id: "device-a",
        api_key: "sk-test",
      })
    );
  });

  it("can identify a typed address", async () => {
    vi.mocked(commands.identifyTiinyCmd).mockResolvedValue({ ...device, link: "network" });
    render(<Tiiny />);

    fireEvent.change(screen.getByLabelText(/ip address/i), { target: { value: "192.168.50.2" } });
    fireEvent.click(screen.getByRole("button", { name: /^check$/i }));

    expect(await screen.findByRole("button", { name: /use this device/i })).toBeInTheDocument();
    expect(commands.identifyTiinyCmd).toHaveBeenCalledWith("192.168.50.2");
    expect(commands.getTiinyStatusCmd).not.toHaveBeenCalled();
  });

  it("forgets the saved key when a different device is chosen", async () => {
    useSettingsStore.setState({
      ai_providers: [
        {
          name: "Tiiny",
          provider_type: "tiiny",
          api_url: "http://10.0.0.9",
          api_key: "sk-old",
          model: "openai/gpt-oss-20b",
          device_id: "device-old",
        },
      ],
    });
    render(<Tiiny />);
    await waitFor(() => expect(commands.getTiinyStatusCmd).toHaveBeenCalled());

    fireEvent.click(screen.getByRole("button", { name: /find tiiny/i }));
    fireEvent.click(await screen.findByRole("button", { name: /use this device/i }));

    expect(screen.getByLabelText(/api key/i)).toHaveValue("");
  });

  it("asks before loading or unloading", async () => {
    render(<Tiiny />);
    await connect();

    fireEvent.click(screen.getByRole("button", { name: /^load$/i }));
    expect(commands.loadTiinyModelCmd).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole("button", { name: /confirm load/i }));
    await waitFor(() =>
      expect(commands.loadTiinyModelCmd).toHaveBeenCalledWith(expect.anything(), "Qwen/Qwen3.6-35B-A3B")
    );

    fireEvent.click(await screen.findByRole("button", { name: /^unload$/i }));
    expect(commands.unloadTiinyModelCmd).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole("button", { name: /confirm unload/i }));
    await waitFor(() =>
      expect(commands.unloadTiinyModelCmd).toHaveBeenCalledWith(expect.anything(), "openai/gpt-oss-20b")
    );
  });

  it("warns when several network addresses claim one device", async () => {
    vi.mocked(commands.discoverTiinyCmd).mockResolvedValue([
      { ...device, link: "network" },
      { ...device, link: "network", address: "192.168.50.66" },
    ]);
    render(<Tiiny />);

    fireEvent.click(screen.getByRole("button", { name: /find tiiny/i }));

    expect(await screen.findByText(/more than one address/i)).toBeInTheDocument();
    expect(screen.getAllByRole("button", { name: /use this device/i })).toHaveLength(2);
  });

  it("forgets the key when the same device appears at another address", async () => {
    vi.mocked(commands.discoverTiinyCmd).mockResolvedValue([
      device,
      { ...device, link: "network", address: "192.168.50.66" },
    ]);
    render(<Tiiny />);
    fireEvent.click(screen.getByRole("button", { name: /find tiiny/i }));
    const [first, second] = await screen.findAllByRole("button", { name: /use this device/i });
    fireEvent.click(first);
    fireEvent.change(screen.getByLabelText(/api key/i), { target: { value: "sk-test" } });

    fireEvent.click(second);

    expect(screen.getByLabelText(/api key/i)).toHaveValue("");
  });

  it("does not overwrite another provider that is already called Tiiny", async () => {
    useSettingsStore.setState({
      ai_providers: [
        { name: "Tiiny", provider_type: "custom", api_url: "https://x", api_key: "k", model: "m" },
      ],
    });
    render(<Tiiny />);
    await connect();

    fireEvent.click(screen.getByRole("button", { name: /use for chat/i }));

    await waitFor(() =>
      expect(commands.saveAiProviderCmd).toHaveBeenCalledWith(
        expect.objectContaining({ name: "Tiiny 2" })
      )
    );
    expect(useSettingsStore.getState().ai_providers).toHaveLength(2);
  });

  it("ignores a slow poll that answers after a newer refresh", async () => {
    const loading = { ...status, models: [{ ...status.models[0], state: "loading" }] };
    let answerSlowPoll: (value: typeof loading) => void = () => {};
    vi.mocked(commands.getTiinyStatusCmd)
      .mockResolvedValueOnce(loading)
      .mockImplementationOnce(() => new Promise((resolve) => (answerSlowPoll = resolve)));
    render(<Tiiny />);
    await connect();
    await waitFor(() => expect(commands.getTiinyStatusCmd).toHaveBeenCalledTimes(2), {
      timeout: 6000,
    });

    fireEvent.click(screen.getByRole("button", { name: /^refresh$/i }));
    await screen.findByText("running");
    await act(async () => answerSlowPoll(loading));

    expect(screen.getByText("running")).toBeInTheDocument();
    expect(screen.queryByText("loading")).not.toBeInTheDocument();
  });

  it("saves a loaded model as the active provider, without tools when unlicensed", async () => {
    render(<Tiiny />);
    await connect();

    fireEvent.click(screen.getByRole("button", { name: /use for chat/i }));

    await waitFor(() =>
      expect(commands.saveAiProviderCmd).toHaveBeenCalledWith(
        expect.objectContaining({
          name: "Tiiny",
          model: "openai/gpt-oss-20b",
          device_id: "device-a",
          supports_tool_calling: false,
        })
      )
    );
    expect(useSettingsStore.getState().active_provider).toBe("Tiiny");
    expect(useSettingsStore.getState().ai_providers).toHaveLength(1);
  });
});
