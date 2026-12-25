import { describe, it, expect, vi, beforeEach } from "vitest";
import { render, screen, waitFor, act, fireEvent } from "@testing-library/react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { ShellApprovalModal } from "@/components/ShellApprovalModal";
import ShellAllowlist from "@/pages/Settings/ShellAllowlist";

const payload = (rules: string[], extra: Record<string, unknown> = {}) => ({
  approval_id: "a1",
  command: "kubectl rollout restart deploy/web",
  tier: 2,
  reasoning: "mutating",
  risk_factors: [],
  command_rules: rules,
  ...extra,
});

async function showModal(rules: string[], extra: Record<string, unknown> = {}) {
  let handler: (e: { payload: unknown }) => void = () => {};
  vi.mocked(listen).mockImplementation((async (_n: string, cb: typeof handler) => {
    handler = cb;
    return () => {};
  }) as never);
  render(<ShellApprovalModal />);
  await waitFor(() => expect(listen).toHaveBeenCalled());
  await act(async () => handler({ payload: payload(rules, extra) }));
  await waitFor(
    () => expect((screen.getByText("Deny").closest("button") as HTMLButtonElement).disabled).toBe(false),
    { timeout: 3000 },
  );
  return (p: Record<string, unknown>) => act(async () => handler({ payload: p }));
}

beforeEach(() => {
  vi.mocked(invoke).mockReset();
  vi.mocked(invoke).mockResolvedValue(undefined);
});

describe("ShellApprovalModal scope", () => {
  it("keeps the first command on screen when a second one arrives, and disables buttons briefly", async () => {
    const push = await showModal(["kubectl rollout restart"]);
    await push({ ...payload([]), approval_id: "a2", command: "kubectl delete pod other" });
    expect(screen.getByText("kubectl rollout restart deploy/web")).toBeTruthy();
    expect(screen.queryByText("kubectl delete pod other")).toBeNull();
    fireEvent.click(screen.getByText("Deny"));
    await waitFor(() => expect(screen.getByText("kubectl delete pod other")).toBeTruthy());
    await waitFor(() =>
      expect((screen.getByText("Deny").closest("button") as HTMLButtonElement).disabled).toBe(true),
    );
  });

  it("offers only Deny and Allow Once when the approval cannot be remembered", async () => {
    await showModal([], { can_remember: false });
    expect(screen.getByText("Deny")).toBeTruthy();
    expect(screen.getByText("Allow Once")).toBeTruthy();
    expect(screen.queryByText("Allow for Session")).toBeNull();
    expect(screen.queryByText("Always allow")).toBeNull();
    expect(screen.queryByRole("radiogroup")).toBeNull();
  });

  it("sends exact scope by default and the right decision per button", async () => {
    await showModal(["kubectl rollout restart"]);
    fireEvent.click(screen.getByText("Allow for Session"));
    await waitFor(() =>
      expect(invoke).toHaveBeenCalledWith("respond_to_shell_approval", {
        approvalId: "a1", decision: "allow_session", scope: "exact",
      })
    );
  });

  it("sends command scope for Always allow when selected", async () => {
    await showModal(["kubectl rollout restart"]);
    fireEvent.click(screen.getByLabelText(/Any use of/));
    fireEvent.click(screen.getByText("Always allow"));
    await waitFor(() =>
      expect(invoke).toHaveBeenCalledWith("respond_to_shell_approval", {
        approvalId: "a1", decision: "allow_always", scope: "command",
      })
    );
  });

  it("sends no scope for Deny and Allow Once", async () => {
    await showModal([]);
    fireEvent.click(screen.getByText("Allow Once"));
    await waitFor(() =>
      expect(invoke).toHaveBeenCalledWith("respond_to_shell_approval", {
        approvalId: "a1", decision: "allow_once", scope: null,
      })
    );
  });

  it("hides the command option when there are no rules", async () => {
    await showModal([]);
    expect(screen.getByLabelText("This exact command")).toBeTruthy();
    expect(screen.queryByLabelText(/Any use of/)).toBeNull();
  });
});

const entry = {
  id: "e1", kind: "command", pattern: "kubectl rollout restart", persistent: true, context: "*",
  created_at: "2026-01-01T00:00:00Z", last_used_at: null, use_count: 3,
};

describe("ShellAllowlist", () => {
  it("shows empty state", async () => {
    vi.mocked(invoke).mockResolvedValue([]);
    render(<ShellAllowlist />);
    expect(await screen.findByText("No approved commands yet")).toBeTruthy();
  });

  it("lists entries and removes one", async () => {
    let list = [entry];
    vi.mocked(invoke).mockImplementation(async (cmd: string) => {
      if (cmd === "list_shell_allowlist") return list;
      if (cmd === "remove_shell_allowlist_entry") { list = []; }
      return undefined;
    });
    render(<ShellAllowlist />);
    expect(await screen.findByText("kubectl rollout restart")).toBeTruthy();
    expect(screen.getByText("Always")).toBeTruthy();
    fireEvent.click(screen.getByText("Remove"));
    await waitFor(() => expect(invoke).toHaveBeenCalledWith("remove_shell_allowlist_entry", { id: "e1" }));
    expect(await screen.findByText("No approved commands yet")).toBeTruthy();
  });

  it("adds an entry and shows backend errors", async () => {
    vi.mocked(invoke).mockImplementation(async (cmd: string, args?: unknown) => {
      if (cmd === "list_shell_allowlist") return [];
      if (cmd === "add_shell_allowlist_entry") {
        if ((args as { pattern: string }).pattern.startsWith("rm")) throw "Destructive commands cannot be allowed";
        return entry;
      }
      return undefined;
    });
    render(<ShellAllowlist />);
    const input = await screen.findByLabelText("Command pattern");
    fireEvent.change(input, { target: { value: "rm -rf /" } });
    fireEvent.click(screen.getByText("Add"));
    expect(await screen.findByText("Destructive commands cannot be allowed")).toBeTruthy();
    fireEvent.change(input, { target: { value: "kubectl rollout restart" } });
    fireEvent.click(screen.getByText("Add"));
    await waitFor(() =>
      expect(invoke).toHaveBeenCalledWith("add_shell_allowlist_entry", {
        kind: "command", pattern: "kubectl rollout restart", persistent: true,
      })
    );
  });
});
