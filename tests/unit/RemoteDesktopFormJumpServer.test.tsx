import React from "react";
import { describe, it, expect, vi } from "vitest";
import { render, screen, fireEvent, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import {
  ConnectionForm,
  gateJumpServerFlag,
  type ConnectionFormData,
} from "../../src/pages/Remote/RemoteDesktopPage";

vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn().mockResolvedValue(undefined),
}));

describe("RemoteDesktop ConnectionForm SSH tunnel jump-server opt-in", () => {
  it("shows a 'use global jump server' checkbox in the SSH Tunnel tab, checked by default", async () => {
    const user = userEvent.setup();
    render(<ConnectionForm title="Add Connection" onSave={vi.fn().mockResolvedValue(undefined)} onCancel={vi.fn()} />);
    await user.click(screen.getByRole("button", { name: "SSH Tunnel" }));
    fireEvent.click(screen.getByLabelText(/enable ssh tunnel/i));
    const checkbox = screen.getByLabelText(/use global jump server/i);
    expect(checkbox).toBeInTheDocument();
    expect(checkbox).toBeChecked();
  });

  it("can be unchecked to opt out", async () => {
    const user = userEvent.setup();
    render(<ConnectionForm title="Add Connection" onSave={vi.fn().mockResolvedValue(undefined)} onCancel={vi.fn()} />);
    await user.click(screen.getByRole("button", { name: "SSH Tunnel" }));
    fireEvent.click(screen.getByLabelText(/enable ssh tunnel/i));
    fireEvent.click(screen.getByLabelText(/use global jump server/i));
    expect(screen.getByLabelText(/use global jump server/i)).not.toBeChecked();
  });
});

describe("RemoteDesktop handleAdd/handleEdit gate the jump-server flag on ssh_enabled", () => {
  // `gateJumpServerFlag` is the *production* helper exported from
  // RemoteDesktopPage and used by both handleAdd and handleEdit -- it is
  // deliberately imported rather than re-implemented here, so that a
  // regression in the page-level mapping actually fails these tests.
  // It mirrors the `data.ssh_enabled ? … : undefined` convention every other
  // SSH-scoped field in handleAdd/handleEdit already uses, so a connection
  // saved with the SSH tunnel switched off never persists a stale
  // use_global_jump_server: true.

  it("keeps the user's choice while SSH is enabled", () => {
    expect(gateJumpServerFlag({ ssh_enabled: true, use_global_jump_server: true })).toBe(true);
    expect(gateJumpServerFlag({ ssh_enabled: true, use_global_jump_server: false })).toBe(false);
  });

  it("forces false when SSH is disabled, even though the form default is true", () => {
    expect(gateJumpServerFlag({ ssh_enabled: false, use_global_jump_server: true })).toBe(false);
  });

  it("submits use_global_jump_server: false when the SSH tunnel is left off", async () => {
    const onSave = vi.fn().mockResolvedValue(undefined);
    render(<ConnectionForm title="Add Connection" onSave={onSave} onCancel={vi.fn()} />);

    fireEvent.change(document.querySelector("#cf-name")!, { target: { value: "box" } });
    fireEvent.change(document.querySelector("#cf-hostname")!, { target: { value: "10.0.0.5" } });
    fireEvent.change(document.querySelector("#cf-password")!, { target: { value: "pw" } });
    fireEvent.click(screen.getByRole("button", { name: /^save$/i }));

    await waitFor(() => expect(onSave).toHaveBeenCalled());
    const submitted = onSave.mock.calls[0][0] as ConnectionFormData;
    // The form itself still carries the default-on preference...
    expect(submitted.ssh_enabled).toBe(false);
    expect(submitted.use_global_jump_server).toBe(true);
    // ...and the page-level mapping is what must zero it out.
    expect(gateJumpServerFlag(submitted)).toBe(false);
  });
});
