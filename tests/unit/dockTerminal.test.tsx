import { describe, it, expect, vi, beforeEach } from "vitest";
import { render, screen, fireEvent } from "@testing-library/react";
import { MemoryRouter } from "react-router-dom";
import { invoke } from "@tauri-apps/api/core";
import { BottomPanel } from "@/components/BottomPanel";
import { KubernetesPage } from "@/pages/Kubernetes/KubernetesPage";
import { useKubernetesStore } from "@/stores/kubernetesStore";
import {
  useBottomPanelStore,
  BottomPanelTabType,
  DEFAULT_PANEL_HEIGHT,
} from "@/stores/bottomPanelStore";

vi.mock("@/components/dock/LogsTab", () => ({
  LogsTab: () => <div data-testid="logs-tab-stub" />,
}));
vi.mock("@/components/dock/TerminalTab", () => ({
  TerminalTab: ({ data }: { data: { kubeconfigId?: string } }) => (
    <div data-testid="terminal-tab-stub">{data.kubeconfigId ?? "default"}</div>
  ),
}));

const open = (type: BottomPanelTabType, data: Record<string, unknown> = {}) =>
  useBottomPanelStore.getState().openTab({ type, title: type, data });

const newestTab = () => useBottomPanelStore.getState().tabs.slice(-1)[0]!;

beforeEach(() => {
  useBottomPanelStore.setState({
    isOpen: false,
    height: DEFAULT_PANEL_HEIGHT,
    tabs: [],
    activeTabId: null,
    nextTabIndex: 1,
  });
  useKubernetesStore.setState({ selectedClusterId: null });
  vi.mocked(invoke).mockResolvedValue([]);
});

describe("dock terminal tab", () => {
  it("places the new-terminal button right after the tab strip", () => {
    open(BottomPanelTabType.POD_LOGS, { clusterId: "c1" });
    render(<BottomPanel />);
    expect(screen.getByRole("tablist").nextElementSibling).toBe(
      screen.getByLabelText("New terminal")
    );
    expect(screen.getByRole("tablist").className).not.toContain("flex-1");
  });

  it("uses the cluster of the active log tab", () => {
    useKubernetesStore.setState({ selectedClusterId: "other" });
    open(BottomPanelTabType.POD_LOGS, { clusterId: "c1" });
    render(<BottomPanel />);
    fireEvent.click(screen.getByLabelText("New terminal"));
    expect(newestTab().type).toBe(BottomPanelTabType.TERMINAL);
    expect(newestTab().data).toEqual({ kubeconfigId: "c1" });
  });

  it("falls back to the connected cluster", () => {
    useKubernetesStore.setState({ selectedClusterId: "c2" });
    open(BottomPanelTabType.CREATE_RESOURCE);
    useBottomPanelStore.setState({ activeTabId: null });
    render(<BottomPanel />);
    fireEvent.click(screen.getByLabelText("New terminal"));
    expect(newestTab().data).toEqual({ kubeconfigId: "c2" });
  });

  it("keeps a terminal session mounted while another tab is shown", () => {
    open(BottomPanelTabType.TERMINAL, { kubeconfigId: "c1" });
    open(BottomPanelTabType.POD_LOGS, { clusterId: "c1" });
    render(<BottomPanel />);
    expect(screen.getByTestId("logs-tab-stub")).toBeInTheDocument();
    expect(screen.getByTestId("terminal-tab-stub")).not.toBeVisible();
  });
});

describe("Kubernetes page", () => {
  it("does not mount a second dock (the app shell owns it)", () => {
    open(BottomPanelTabType.POD_LOGS, { clusterId: "c1" });
    render(
      <MemoryRouter>
        <KubernetesPage />
      </MemoryRouter>
    );
    expect(screen.queryByTestId("bottom-panel")).toBeNull();
  });
});
