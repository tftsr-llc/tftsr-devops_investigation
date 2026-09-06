import React from "react";
import { describe, it, expect, vi } from "vitest";
import { render, screen, fireEvent } from "@testing-library/react";
import { ConnectionForm } from "@/components/Database/ConnectionForm";

describe("ConnectionForm SSH tunnel jump-server opt-in", () => {
  it("does not show the jump-server checkbox until SSH tunnel is enabled", () => {
    render(<ConnectionForm onSubmit={vi.fn()} onCancel={vi.fn()} />);
    expect(screen.queryByLabelText(/use global jump server/i)).not.toBeInTheDocument();
  });

  it("shows a 'use global jump server' checkbox once SSH tunnel is enabled, checked by default", () => {
    render(<ConnectionForm onSubmit={vi.fn()} onCancel={vi.fn()} />);
    fireEvent.click(screen.getByLabelText(/enable ssh tunnel/i));
    const checkbox = screen.getByLabelText(/use global jump server/i);
    expect(checkbox).toBeInTheDocument();
    expect(checkbox).toBeChecked();
  });

  it("can be unchecked to opt out of jump-server routing for this connection", () => {
    render(<ConnectionForm onSubmit={vi.fn()} onCancel={vi.fn()} />);
    fireEvent.click(screen.getByLabelText(/enable ssh tunnel/i));
    fireEvent.click(screen.getByLabelText(/use global jump server/i));
    expect(screen.getByLabelText(/use global jump server/i)).not.toBeChecked();
  });

  it("hides the jump-server checkbox again when SSH tunnel is disabled", () => {
    render(<ConnectionForm onSubmit={vi.fn()} onCancel={vi.fn()} />);
    const sshToggle = screen.getByLabelText(/enable ssh tunnel/i);
    fireEvent.click(sshToggle);
    expect(screen.getByLabelText(/use global jump server/i)).toBeInTheDocument();
    fireEvent.click(sshToggle);
    expect(screen.queryByLabelText(/use global jump server/i)).not.toBeInTheDocument();
  });
});
