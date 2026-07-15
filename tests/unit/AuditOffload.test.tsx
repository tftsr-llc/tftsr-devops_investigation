import React from "react";
import { describe, it, expect, beforeEach, vi } from "vitest";
import { render, screen, waitFor, fireEvent } from "@testing-library/react";
import { AuditOffloadSettings } from "@/pages/Settings/AuditOffload";
import { invoke } from "@/lib/invoke";

vi.mock("@/lib/invoke", () => ({ invoke: vi.fn() }));
vi.mock("sonner", () => ({ toast: { success: vi.fn(), error: vi.fn() } }));

const mockInvoke = invoke as unknown as ReturnType<typeof vi.fn>;

function wire(overrides: Record<string, unknown> = {}) {
  const status = {
    entitled: true,
    enabled: false,
    configured: true,
    running: false,
    target: "u@h:5432/d (tls=true)",
    require_tls: true,
    offload_audit: true,
    offload_issues: true,
    schema_name: "trcaa_offload",
    host: "pg.acme.internal",
    port: 5432,
    dbname: "compliance",
    username: "trcaa_writer",
    last_error: "",
    last_success_at: "",
    ...overrides,
  };
  mockInvoke.mockImplementation((cmd: string) => {
    if (cmd === "offload_status") return Promise.resolve(status);
    return Promise.resolve(null);
  });
}

describe("AuditOffloadSettings", () => {
  beforeEach(() => mockInvoke.mockReset());

  it("loads the saved target into the form", async () => {
    wire();
    render(<AuditOffloadSettings />);
    await waitFor(() => expect(screen.getByLabelText("Host")).toHaveValue("pg.acme.internal"));
    expect(screen.getByLabelText("Database")).toHaveValue("compliance");
    expect(screen.getByLabelText("Username")).toHaveValue("trcaa_writer");
  });

  it("tests the connection with the entered config", async () => {
    wire();
    render(<AuditOffloadSettings />);
    const btn = await screen.findByRole("button", { name: /Test connection/i });
    fireEvent.click(btn);
    await waitFor(() =>
      expect(mockInvoke).toHaveBeenCalledWith(
        "offload_test_connection",
        expect.objectContaining({ config: expect.objectContaining({ host: "pg.acme.internal", requireTls: true }) }),
      ),
    );
  });

  it("enables offload when configured", async () => {
    wire();
    render(<AuditOffloadSettings />);
    const btn = await screen.findByRole("button", { name: /^Enable$/i });
    fireEvent.click(btn);
    await waitFor(() => expect(mockInvoke).toHaveBeenCalledWith("offload_set_enabled", { enabled: true }));
  });

  it("disables the enable button until a target is configured", async () => {
    wire({ configured: false });
    render(<AuditOffloadSettings />);
    const btn = await screen.findByRole("button", { name: /^Enable$/i });
    expect(btn).toBeDisabled();
  });
});
