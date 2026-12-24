import { describe, it, expect, vi, beforeEach } from "vitest";
import { render, screen, waitFor, act } from "@testing-library/react";
import { MemoryRouter } from "react-router-dom";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { KubernetesPage } from "@/pages/Kubernetes/KubernetesPage";
import KubeconfigManager from "@/pages/Settings/KubeconfigManager";
import { useKubernetesStore } from "@/stores/kubernetesStore";

const imported = (id: string, is_active: boolean) => ({
  id,
  name: id,
  context: id,
  is_active,
  source_path: `/k/${id}`,
});

let configs: ReturnType<typeof imported>[] = [];

beforeEach(() => {
  vi.mocked(listen).mockClear();
  vi.mocked(invoke).mockReset();
  vi.mocked(invoke).mockImplementation(async (cmd: string) => {
    if (cmd === "list_kubeconfigs") return configs;
    if (cmd === "get_kubeconfig_sync_settings") return { watch_dir: null, verify_certificates: false };
    return [];
  });
});

const page = () =>
  render(
    <MemoryRouter>
      <KubernetesPage />
    </MemoryRouter>
  );

describe("deactivated imported kubeconfigs", () => {
  it("are not reconnected when the page is reopened", async () => {
    configs = [imported("stale", false)];
    useKubernetesStore.setState({ selectedClusterId: "stale" });
    page();
    await waitFor(() => expect(useKubernetesStore.getState().selectedClusterId).toBeNull());
    expect(invoke).not.toHaveBeenCalledWith("connect_cluster_from_kubeconfig", { id: "stale" });
  });

  it("are dropped from the selection when the file changes underneath", async () => {
    configs = [imported("live", true)];
    useKubernetesStore.setState({ selectedClusterId: "live" });
    page();
    await waitFor(() =>
      expect(invoke).toHaveBeenCalledWith("connect_cluster_from_kubeconfig", { id: "live" })
    );
    configs = [imported("live", false)];
    await act(async () => {
      vi.mocked(listen)
        .mock.calls.filter((c) => c[0] === "kubeconfigs-changed")
        .forEach((c) => (c[1] as (e: unknown) => void)({ payload: null }));
    });
    await waitFor(() => expect(useKubernetesStore.getState().selectedClusterId).toBeNull());
  });

  it("cannot be tested until activated", async () => {
    configs = [imported("stale", false)];
    render(<KubeconfigManager />);
    expect(await screen.findByRole("button", { name: /test/i })).toBeDisabled();
  });
});
