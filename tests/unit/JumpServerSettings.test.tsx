import React from "react";
import { describe, it, expect, beforeEach, vi } from "vitest";
import { render, screen, waitFor, fireEvent } from "@testing-library/react";
import { JumpServerSettings } from "@/pages/Settings/JumpServerSettings";
import { invoke } from "@/lib/invoke";

vi.mock("@/lib/invoke", () => ({ invoke: vi.fn() }));
vi.mock("sonner", () => ({ toast: { success: vi.fn(), error: vi.fn() } }));

const mockInvoke = invoke as unknown as ReturnType<typeof vi.fn>;

function wire(overrides: Record<string, unknown> | null = {}) {
  const config =
    overrides === null
      ? null
      : {
          enabled: false,
          hostname: "bastion.acme.internal",
          port: 22,
          username: "jumpuser",
          has_password: true,
          private_key_path: null,
          has_private_key_data: false,
          has_key_passphrase: false,
          ...overrides,
        };
  mockInvoke.mockImplementation((cmd: string) => {
    if (cmd === "load_jump_server_config") return Promise.resolve(config);
    return Promise.resolve(null);
  });
}

describe("JumpServerSettings", () => {
  beforeEach(() => mockInvoke.mockReset());

  it("loads the saved jump server config into the form", async () => {
    wire();
    render(<JumpServerSettings />);
    await waitFor(() => expect(screen.getByLabelText("Host")).toHaveValue("bastion.acme.internal"));
    expect(screen.getByLabelText("Port")).toHaveValue(22);
    expect(screen.getByLabelText("Username")).toHaveValue("jumpuser");
  });

  it("renders an empty form when no jump server is configured yet", async () => {
    wire(null);
    render(<JumpServerSettings />);
    await waitFor(() => expect(mockInvoke).toHaveBeenCalledWith("load_jump_server_config"));
    expect(screen.getByLabelText("Host")).toHaveValue("");
    expect(screen.getByLabelText("Port")).toHaveValue(22);
  });

  it("never puts a plaintext secret value into the password field", async () => {
    wire({ has_password: true });
    render(<JumpServerSettings />);
    await waitFor(() => expect(screen.getByLabelText("Host")).toHaveValue("bastion.acme.internal"));
    // The backend only ever tells us *whether* a secret is stored -- it
    // never returns the plaintext value -- so the password input must always
    // start blank, never pre-filled with anything resembling a secret.
    expect(screen.getByLabelText("Password")).toHaveValue("");
  });

  it("saves the config with entered fields", async () => {
    wire();
    render(<JumpServerSettings />);
    await waitFor(() => expect(screen.getByLabelText("Host")).toHaveValue("bastion.acme.internal"));
    fireEvent.change(screen.getByLabelText("Password"), { target: { value: "new-secret-pw" } });
    const saveBtn = await screen.findByRole("button", { name: /^Save$/i });
    fireEvent.click(saveBtn);
    await waitFor(() =>
      expect(mockInvoke).toHaveBeenCalledWith(
        "save_jump_server_config",
        expect.objectContaining({
          input: expect.objectContaining({
            hostname: "bastion.acme.internal",
            username: "jumpuser",
            password: "new-secret-pw",
          }),
        }),
      ),
    );
  });

  it("does not resend an unchanged password when the field is left blank", async () => {
    wire({ has_password: true });
    render(<JumpServerSettings />);
    await waitFor(() => expect(screen.getByLabelText("Host")).toHaveValue("bastion.acme.internal"));
    const saveBtn = await screen.findByRole("button", { name: /^Save$/i });
    fireEvent.click(saveBtn);
    await waitFor(() => expect(mockInvoke).toHaveBeenCalledWith("save_jump_server_config", expect.anything()));
    const call = mockInvoke.mock.calls.find((c) => c[0] === "save_jump_server_config");
    expect(call?.[1].input.password).toBeUndefined();
  });

  it("toggles the enabled switch and saves", async () => {
    wire({ enabled: false });
    render(<JumpServerSettings />);
    await waitFor(() => expect(screen.getByLabelText("Host")).toHaveValue("bastion.acme.internal"));
    const toggle = screen.getByRole("checkbox", { name: /enable global jump server/i });
    fireEvent.click(toggle);
    const saveBtn = await screen.findByRole("button", { name: /^Save$/i });
    fireEvent.click(saveBtn);
    await waitFor(() =>
      expect(mockInvoke).toHaveBeenCalledWith(
        "save_jump_server_config",
        expect.objectContaining({ input: expect.objectContaining({ enabled: true }) }),
      ),
    );
  });

  it("clamps an invalid port to 22 before saving (SUGGESTION H)", async () => {
    wire();
    render(<JumpServerSettings />);
    await waitFor(() => expect(screen.getByLabelText("Host")).toHaveValue("bastion.acme.internal"));
    fireEvent.change(screen.getByLabelText("Port"), { target: { value: "" } });
    const saveBtn = await screen.findByRole("button", { name: /^Save$/i });
    fireEvent.click(saveBtn);
    await waitFor(() =>
      expect(mockInvoke).toHaveBeenCalledWith(
        "save_jump_server_config",
        expect.objectContaining({ input: expect.objectContaining({ port: 22 }) }),
      ),
    );
  });

  it("tests the connection", async () => {
    wire();
    mockInvoke.mockImplementation((cmd: string) => {
      if (cmd === "load_jump_server_config")
        return Promise.resolve({
          enabled: true,
          hostname: "bastion.acme.internal",
          port: 22,
          username: "jumpuser",
          has_password: true,
          private_key_path: null,
          has_private_key_data: false,
          has_key_passphrase: false,
        });
      if (cmd === "test_jump_server_connection") return Promise.resolve("Connected successfully to bastion.acme.internal:22");
      return Promise.resolve(null);
    });
    render(<JumpServerSettings />);
    const btn = await screen.findByRole("button", { name: /Test saved connection/i });
    fireEvent.click(btn);
    await waitFor(() => expect(mockInvoke).toHaveBeenCalledWith("test_jump_server_connection"));
  });
});
