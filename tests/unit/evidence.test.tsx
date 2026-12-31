import { describe, it, expect, vi, beforeEach } from "vitest";
import { render, screen, waitFor, act, fireEvent } from "@testing-library/react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { save } from "@tauri-apps/plugin-dialog";
import { EvidencePanel } from "@/components/EvidencePanel";
import EvidenceTargets from "@/pages/Settings/EvidenceTargets";
import { ShellApprovalModal } from "@/components/ShellApprovalModal";
import { useLicenseStore } from "@/stores/licenseStore";

vi.mock("@tauri-apps/plugin-dialog", () => ({ save: vi.fn(), open: vi.fn() }));

const target = {
  id: "t1",
  name: "web",
  hostname: "web.example",
  port: 22,
  username: "ops",
  os: "linux",
  key_path: null,
  has_secret: false,
  secret_kind: null,
  jump_target_id: null,
  use_sudo: false,
  host_key: null,
};
const record = {
  id: "c1",
  issue_id: "i1",
  host: "web.example",
  artifacts: '["processes"]',
  reason: "odd process",
  status: "partial",
  sha256: "ab".repeat(32),
  size: 2048,
  summary: '{"permission_denied":true,"leftover":"/tmp/trcaa.x"}',
  created_at: "2026-12-31 10:00:00",
  downloaded_at: null,
};

let replies: Record<string, unknown>;
const calls = (cmd: string) => vi.mocked(invoke).mock.calls.filter((c) => c[0] === cmd);

function license(entitlements: string[]) {
  useLicenseStore.setState({
    enforcementEnabled: true,
    licenseState: { type: "ValidOnline", entitlements } as never,
  });
}

beforeEach(() => {
  replies = { list_evidence_targets: [target], list_evidence: [record] };
  vi.mocked(invoke).mockReset();
  vi.mocked(invoke).mockImplementation((async (cmd: string) => replies[cmd]) as never);
  license(["AGENTIC"]);
});

describe("EvidencePanel", () => {
  it("collects the chosen things from the chosen target with a reason", async () => {
    replies.collect_evidence = record;
    render(<EvidencePanel issueId="i1" />);
    fireEvent.click(screen.getByRole("button", { name: /evidence/i }));
    await screen.findByRole("option", { name: /web/ });
    const collect = screen.getByRole("button", { name: "Collect" });
    expect(collect).toBeDisabled();
    fireEvent.change(screen.getByLabelText("Target"), { target: { value: "t1" } });
    fireEvent.change(screen.getByLabelText("Reason"), { target: { value: "odd process" } });
    fireEvent.click(screen.getByLabelText("network"));
    fireEvent.click(collect);
    await waitFor(() => expect(calls("collect_evidence")).toHaveLength(1));
    expect(calls("collect_evidence")[0][1]).toEqual({
      issueId: "i1",
      targetId: "t1",
      collections: ["system", "processes", "persistence", "logins"],
      reason: "odd process",
    });
  });

  it("shows what was missed and left behind, and saves a copy under the evidence name", async () => {
    vi.mocked(save).mockResolvedValue("/x/evidence-c1.zip");
    render(<EvidencePanel issueId="i1" />);
    fireEvent.click(screen.getByRole("button", { name: /evidence/i }));
    await screen.findByText(/permission was denied/i);
    expect(screen.getByText(/\/tmp\/trcaa\.x/)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Download" }));
    await waitFor(() => expect(calls("export_evidence")).toHaveLength(1));
    expect(vi.mocked(save).mock.calls[0][0]).toMatchObject({ defaultPath: "evidence-c1.zip" });
    expect(calls("export_evidence")[0][1]).toEqual({ collectionId: "c1", path: "/x/evidence-c1.zip" });
  });

  it("lets the user read a file inside an archive", async () => {
    replies.list_evidence_files = [{ name: "results/Linux.Sys.Users.json", size: 3 }];
    replies.read_evidence_file = '{"User":"root"}';
    render(<EvidencePanel issueId="i1" />);
    fireEvent.click(screen.getByRole("button", { name: /evidence/i }));
    fireEvent.click(await screen.findByRole("button", { name: "View files" }));
    fireEvent.click(await screen.findByRole("button", { name: /Linux\.Sys\.Users/ }));
    expect(await screen.findByText('{"User":"root"}')).toBeTruthy();
  });

  it("keeps stored evidence usable without the license but offers no collection", async () => {
    license([]);
    render(<EvidencePanel issueId="i1" />);
    fireEvent.click(screen.getByRole("button", { name: /evidence/i }));
    expect(await screen.findByRole("button", { name: "Download" })).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Collect" })).toBeNull();
  });
});

describe("EvidenceTargets", () => {
  it("saves a new target without sending a secret that was not typed", async () => {
    replies.list_evidence_targets = [];
    replies.save_evidence_target = "t2";
    render(<EvidenceTargets />);
    fireEvent.change(screen.getByLabelText("Name"), { target: { value: "db" } });
    fireEvent.change(screen.getByLabelText("Host"), { target: { value: "db.example" } });
    fireEvent.change(screen.getByLabelText("User"), { target: { value: "ops" } });
    fireEvent.click(screen.getByRole("button", { name: "Save target" }));
    await waitFor(() => expect(calls("save_evidence_target")).toHaveLength(1));
    expect(calls("save_evidence_target")[0][1]).toEqual({
      target: {
        id: null,
        name: "db",
        hostname: "db.example",
        port: 22,
        username: "ops",
        os: "linux",
        key_path: null,
        secret: null,
        secret_kind: null,
        jump_target_id: null,
        use_sudo: false,
      },
    });
  });

  it("asks before trusting an unknown host key, for the host it came from", async () => {
    replies.test_evidence_target = {
      status: "unknown_host",
      target_id: "jump1",
      fingerprint: "SHA256:abc",
      message: "Unknown host",
    };
    render(<EvidenceTargets />);
    fireEvent.click(await screen.findByRole("button", { name: "Test" }));
    await screen.findByText("SHA256:abc");
    expect(calls("confirm_evidence_host_key")).toHaveLength(0);
    fireEvent.click(screen.getByRole("button", { name: "Trust this key" }));
    await waitFor(() => expect(calls("confirm_evidence_host_key")).toHaveLength(1));
    expect(calls("confirm_evidence_host_key")[0][1]).toEqual({
      targetId: "jump1",
      fingerprint: "SHA256:abc",
    });
  });
});

describe("EvidenceTargets safety", () => {
  const unknown = {
    status: "unknown_host",
    target_id: "j1",
    fingerprint: "SHA256:abc",
    message: "Unknown host",
  };
  const jump = { ...target, id: "j1", name: "bastion", hostname: "bastion.example", has_secret: true };

  it("names the host a fingerprint came from", async () => {
    replies.list_evidence_targets = [{ ...target, jump_target_id: "j1" }, jump];
    replies.test_evidence_target = unknown;
    render(<EvidenceTargets />);
    fireEvent.click((await screen.findAllByRole("button", { name: "Test" }))[0]);
    expect(await screen.findByText(/bastion \(bastion\.example:22\)/)).toBeTruthy();
  });

  it("drops a test result when a target changes, so it cannot be trusted later", async () => {
    replies.test_evidence_target = unknown;
    replies.save_evidence_target = "t1";
    render(<EvidenceTargets />);
    fireEvent.click(await screen.findByRole("button", { name: "Test" }));
    await screen.findByText("SHA256:abc");
    fireEvent.click(screen.getByRole("button", { name: "Edit" }));
    fireEvent.click(screen.getByRole("button", { name: "Save target" }));
    await waitFor(() => expect(screen.queryByText("SHA256:abc")).toBeNull());
  });

  it("clears a typed secret when its kind changes and says what is saved", async () => {
    replies.list_evidence_targets = [jump];
    replies.save_evidence_target = "j1";
    render(<EvidenceTargets />);
    expect(await screen.findByText(/secret saved/i)).toBeTruthy();
    const kind = screen.getByLabelText("Saved secret");
    fireEvent.change(kind, { target: { value: "password" } });
    fireEvent.change(screen.getByLabelText(/^Secret/), { target: { value: "hunter2" } });
    fireEvent.change(kind, { target: { value: "key" } });
    expect(screen.getByLabelText(/^Private key/)).toHaveValue("");
  });

  it("asks before deleting and can forget a saved host key", async () => {
    replies.list_evidence_targets = [{ ...target, host_key: "SHA256:old" }];
    render(<EvidenceTargets />);
    fireEvent.click(await screen.findByRole("button", { name: "Delete" }));
    expect(calls("delete_evidence_target")).toHaveLength(0);
    fireEvent.click(screen.getByRole("button", { name: "Confirm delete" }));
    await waitFor(() => expect(calls("delete_evidence_target")).toHaveLength(1));
    fireEvent.click(screen.getByRole("button", { name: "Forget saved key" }));
    await waitFor(() => expect(calls("forget_evidence_host_key")).toHaveLength(1));
    expect(calls("forget_evidence_host_key")[0][1]).toEqual({ targetId: "t1" });
  });
});

describe("EvidenceTargets after trusting", () => {
  it("offers to forget the key just trusted, and disarms an old delete", async () => {
    replies.list_evidence_targets = [target];
    replies.test_evidence_target = {
      status: "unknown_host",
      target_id: "t1",
      fingerprint: "SHA256:abc",
      message: "Unknown host",
    };
    vi.mocked(invoke).mockImplementation((async (cmd: string) => {
      if (cmd === "confirm_evidence_host_key") {
        replies.list_evidence_targets = [{ ...target, host_key: "SHA256:abc" }];
      }
      return replies[cmd];
    }) as never);
    render(<EvidenceTargets />);
    fireEvent.click(await screen.findByRole("button", { name: "Delete" }));
    fireEvent.click(screen.getByRole("button", { name: "Test" }));
    expect(screen.queryByRole("button", { name: "Confirm delete" })).toBeNull();
    fireEvent.click(await screen.findByRole("button", { name: "Trust this key" }));
    expect(await screen.findByRole("button", { name: "Forget saved key" })).toBeTruthy();
  });
});

describe("EvidencePanel files", () => {
  it("labels what is shown and never leaves one file under another's error", async () => {
    replies.list_evidence_files = [
      { name: "a.json", size: 1 },
      { name: "b.json", size: 9 },
    ];
    vi.mocked(invoke).mockImplementation((async (cmd: string, args?: { name?: string }) => {
      if (cmd === "read_evidence_file") {
        if (args?.name === "b.json") throw new Error("b.json is too large");
        return "contents of a";
      }
      return replies[cmd];
    }) as never);
    render(<EvidencePanel issueId="i1" />);
    fireEvent.click(screen.getByRole("button", { name: /evidence/i }));
    fireEvent.click(await screen.findByRole("button", { name: "View files" }));
    fireEvent.click(await screen.findByRole("button", { name: /a\.json/ }));
    await screen.findByText("contents of a");
    expect(screen.getByRole("heading", { name: "a.json" })).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: /b\.json/ }));
    await screen.findByText(/too large/);
    expect(screen.queryByText("contents of a")).toBeNull();
  });
});

describe("approval dialog", () => {
  async function show(extra: Record<string, unknown>) {
    let handler: (e: { payload: unknown }) => void = () => {};
    vi.mocked(listen).mockImplementation((async (_n: string, cb: typeof handler) => {
      handler = cb;
      return () => {};
    }) as never);
    render(<ShellApprovalModal />);
    await waitFor(() => expect(listen).toHaveBeenCalled());
    await act(async () =>
      handler({
        payload: {
          approval_id: "a1",
          command: "Collect forensic evidence\nReason: why",
          tier: 2,
          reasoning: "r",
          risk_factors: [],
          ...extra,
        },
      }),
    );
  }

  it("keeps the lines of a request and drops shell-only claims for other actions", async () => {
    await show({ can_remember: false });
    expect(screen.getByText(/Collect forensic evidence/).className).toContain("whitespace-pre-wrap");
    expect(screen.queryByText(/30-second timeout/)).toBeNull();
  });

  it("offers no remembered approval without the Kubernetes license", async () => {
    await show({ can_remember: true });
    expect(screen.queryByText("Always allow")).toBeNull();
    expect(screen.queryByText("Allow for Session")).toBeNull();
    expect(screen.getByText("Allow Once")).toBeTruthy();
  });
});
