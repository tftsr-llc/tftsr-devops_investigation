import React from "react";
import { describe, it, expect, vi } from "vitest";
import { render, screen, fireEvent } from "@testing-library/react";
import { ConnectionForm } from "@/components/Database/ConnectionForm";
import type { DatabaseConnection } from "@/stores/databaseStore";

function savedConnection(overrides: Partial<DatabaseConnection> = {}): DatabaseConnection {
  return {
    id: "conn-1",
    name: "prod-pg",
    db_type: "postgresql",
    host: "db.internal",
    port: 5432,
    database_name: "app",
    username: "app_user",
    ssl_enabled: false,
    ssh_enabled: true,
    ssh_hostname: "bastion.example.com",
    ssh_port: 22,
    ssh_username: "jump",
    ssh_auth_method: "password",
    created_at: "2026-01-01 00:00:00",
    updated_at: "2026-01-01 00:00:00",
    ...overrides,
  };
}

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

  /// Finding #5 regression test: editing a saved connection must seed the
  /// checkbox from the persisted value. Hard-coding `true` silently
  /// re-enabled jump-server routing on every edit-and-save.
  it("seeds the checkbox UNCHECKED when editing a connection that opted out", () => {
    render(
      <ConnectionForm
        connection={savedConnection({ use_global_jump_server: false })}
        onSubmit={vi.fn()}
        onCancel={vi.fn()}
      />,
    );
    expect(screen.getByLabelText(/use global jump server/i)).not.toBeChecked();
  });

  it("seeds the checkbox CHECKED when editing a connection that opted in", () => {
    render(
      <ConnectionForm
        connection={savedConnection({ use_global_jump_server: true })}
        onSubmit={vi.fn()}
        onCancel={vi.fn()}
      />,
    );
    expect(screen.getByLabelText(/use global jump server/i)).toBeChecked();
  });

  it("defaults to CHECKED for a brand-new connection with no persisted value", () => {
    render(<ConnectionForm onSubmit={vi.fn()} onCancel={vi.fn()} />);
    fireEvent.click(screen.getByLabelText(/enable ssh tunnel/i));
    expect(screen.getByLabelText(/use global jump server/i)).toBeChecked();
  });

  it("submits the opted-out value unchanged when editing without touching the checkbox", () => {
    const onSubmit = vi.fn();
    render(
      <ConnectionForm
        connection={savedConnection({ use_global_jump_server: false })}
        onSubmit={onSubmit}
        onCancel={vi.fn()}
      />,
    );
    fireEvent.change(screen.getByLabelText(/ssh password/i), {
      target: { value: "pw" },
    });
    fireEvent.click(screen.getByRole("button", { name: /update/i }));
    expect(onSubmit).toHaveBeenCalledWith(
      expect.objectContaining({ use_global_jump_server: false }),
    );
  });
});
