import React from "react";
import { describe, it, expect, vi } from "vitest";
import { render, screen, fireEvent } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { ConnectionForm } from "../../src/pages/Remote/RemoteDesktopPage";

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
