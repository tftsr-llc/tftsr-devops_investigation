import { describe, it, expect, vi, beforeEach } from "vitest";
import { render, screen, fireEvent, waitFor, act } from "@testing-library/react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { open } from "@tauri-apps/plugin-dialog";
import KubeconfigManager from "@/pages/Settings/KubeconfigManager";

vi.mock("@tauri-apps/plugin-dialog", () => ({ open: vi.fn(), save: vi.fn() }));

let settings = { watch_dir: null as string | null, verify_certificates: false };
let configs: unknown[] = [];

beforeEach(() => {
  settings = { watch_dir: null, verify_certificates: false };
  configs = [];
  vi.mocked(invoke).mockReset();
  vi.mocked(listen).mockClear();
  vi.mocked(invoke).mockImplementation(async (cmd: string) => {
    if (cmd === "list_kubeconfigs") return configs;
    if (cmd === "get_kubeconfig_sync_settings") return { ...settings };
    if (cmd === "sync_kubeconfigs") return { added: 2, updated: 1, removed: 0 };
    return undefined;
  });
});

const verifyBox = () => screen.getByRole("checkbox", { name: /verify cluster certificates/i });

describe("Kubeconfig auto import settings", () => {
  it("shows certificate verification off by default and warns about it", async () => {
    render(<KubeconfigManager />);
    await waitFor(() => expect(verifyBox()).not.toBeDisabled());
    expect(verifyBox()).not.toBeChecked();
    expect(screen.getByText(/can be intercepted/i)).toBeInTheDocument();
  });

  it("says that a file opting out stays unverified", async () => {
    settings.verify_certificates = true;
    render(<KubeconfigManager />);
    expect(await screen.findByText(/is still not\s+verified/i)).toBeInTheDocument();
  });

  it("turns certificate verification on", async () => {
    render(<KubeconfigManager />);
    await waitFor(() => expect(verifyBox()).not.toBeDisabled());
    fireEvent.click(verifyBox());
    await waitFor(() =>
      expect(invoke).toHaveBeenCalledWith("set_kubeconfig_verify_certificates", { enabled: true })
    );
  });

  it("sets the watched directory from the folder picker", async () => {
    vi.mocked(open).mockResolvedValue("/home/me/clusters");
    render(<KubeconfigManager />);
    fireEvent.click(screen.getByRole("button", { name: /choose folder/i }));
    await waitFor(() =>
      expect(invoke).toHaveBeenCalledWith("set_kubeconfig_watch_dir", { dir: "/home/me/clusters" })
    );
  });

  it("stops watching the directory", async () => {
    settings.watch_dir = "/home/me/clusters";
    render(<KubeconfigManager />);
    expect(await screen.findByText("/home/me/clusters")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: /stop watching/i }));
    await waitFor(() =>
      expect(invoke).toHaveBeenCalledWith("set_kubeconfig_watch_dir", { dir: null })
    );
  });

  it("rescans on demand and reports the result", async () => {
    render(<KubeconfigManager />);
    fireEvent.click(screen.getByRole("button", { name: /rescan/i }));
    expect(await screen.findByText(/2 added, 1 updated, 0 removed/i)).toBeInTheDocument();
  });

  it("shows where an imported entry came from", async () => {
    configs = [
      { id: "1", name: "a", context: "a", is_active: false, source_path: "/home/me/.kube/a" },
    ];
    render(<KubeconfigManager />);
    expect(await screen.findByText("/home/me/.kube/a")).toBeInTheDocument();
  });

  it("reloads the list when the backend reports a change", async () => {
    render(<KubeconfigManager />);
    await waitFor(() =>
      expect(listen).toHaveBeenCalledWith("kubeconfigs-changed", expect.any(Function))
    );
    configs = [{ id: "2", name: "fresh-cluster", context: "f", is_active: false }];
    const handler = vi.mocked(listen).mock.calls[0]![1] as (e: unknown) => void;
    await act(async () => handler({ payload: null }));
    expect(await screen.findByText("fresh-cluster")).toBeInTheDocument();
  });
});
