import React from "react";
import { describe, it, expect, beforeEach, vi } from "vitest";
import { render, screen, waitFor, fireEvent } from "@testing-library/react";
import { TeamPage } from "@/pages/Team/TeamPage";
import { invoke } from "@/lib/invoke";

vi.mock("@/lib/invoke", () => ({ invoke: vi.fn() }));
vi.mock("sonner", () => ({ toast: { success: vi.fn(), error: vi.fn() } }));

const mockInvoke = invoke as unknown as ReturnType<typeof vi.fn>;

function wire(overrides: Record<string, unknown> = {}) {
  const status = {
    entitled: true,
    enabled: false,
    running: false,
    node_id: "node-abc12345",
    display_name: "My Mac",
    fingerprint: "aabbccddeeff00112233",
    ...overrides,
  };
  const peers = [
    {
      node_id: "peer-1",
      display_name: "Ada",
      fingerprint: "ffee0011223344556677",
      paired: false,
      status: "discovered",
      last_error: "",
      online: true,
    },
  ];
  mockInvoke.mockImplementation((cmd: string) => {
    switch (cmd) {
      case "team_status":
        return Promise.resolve(status);
      case "team_list_peers":
        return Promise.resolve(peers);
      case "team_set_enabled":
        return Promise.resolve();
      case "team_pair_peer":
        return Promise.resolve("ffee0011223344556677");
      default:
        return Promise.resolve(null);
    }
  });
}

describe("TeamPage", () => {
  beforeEach(() => {
    mockInvoke.mockReset();
  });

  it("shows sharing off and a Turn on button", async () => {
    wire();
    render(<TeamPage />);
    await waitFor(() => expect(screen.getByText(/Sharing is off/i)).toBeInTheDocument());
    expect(screen.getByRole("button", { name: /Turn on/i })).toBeInTheDocument();
    // Own fingerprint shown truncated. Awaited rather than asserted
    // synchronously: the "Sharing is off" text above renders from the initial
    // state, so that waitFor can resolve while the status fetch supplying the
    // fingerprint is still in flight -- on a loaded CI runner this raced and
    // the assertion saw the "—" placeholder instead.
    expect(await screen.findByText("aabbccddeeff")).toBeInTheDocument();
  });

  it("enables sharing when Turn on is clicked", async () => {
    wire();
    render(<TeamPage />);
    const btn = await screen.findByRole("button", { name: /Turn on/i });
    fireEvent.click(btn);
    await waitFor(() =>
      expect(mockInvoke).toHaveBeenCalledWith("team_set_enabled", { enabled: true }),
    );
  });

  it("lists discovered peers with a Pair action once sharing is on", async () => {
    wire({ enabled: true, running: true });
    render(<TeamPage />);
    await waitFor(() => expect(screen.getByText("Ada")).toBeInTheDocument());
    const pair = screen.getByRole("button", { name: /^Pair$/i });
    fireEvent.click(pair);
    await waitFor(() =>
      expect(mockInvoke).toHaveBeenCalledWith("team_pair_peer", { nodeId: "peer-1" }),
    );
  });
});
