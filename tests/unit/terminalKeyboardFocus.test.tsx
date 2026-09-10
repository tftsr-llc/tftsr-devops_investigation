// Copyright (c) 2025 Shaun Arman
// MIT License - see LICENSE file for details

/**
 * Cross-component guard: EVERY xterm-backed terminal in the app must give its
 * xterm instance DOM focus, and must refocus on click.
 *
 * The reported bug ("terminal launches, but I am unable to type anything ...
 * same behaviour when using the shell in kubernetes") was not specific to one
 * screen: no terminal component anywhere called `term.focus()`, so xterm's
 * helper textarea never held focus and every keystroke was delivered to
 * document.body. This file pins the fix for the remaining surfaces (ShellTab,
 * the two Kubernetes interactive modals, and the Proxmox XtermConsole) so a
 * future terminal cannot silently regress to unfocusable.
 */

import { describe, it, expect, vi, beforeEach } from "vitest";
import { render, screen, waitFor, fireEvent } from "@testing-library/react";

const focusSpy = vi.fn();

vi.mock("xterm", () => {
  class FakeTerminal {
    onData = vi.fn(() => ({ dispose: vi.fn() }));
    onResize = vi.fn(() => ({ dispose: vi.fn() }));
    onSelectionChange = vi.fn(() => ({ dispose: vi.fn() }));
    attachCustomKeyEventHandler = vi.fn();
    getSelection = vi.fn(() => "");
    open = vi.fn();
    write = vi.fn();
    reset = vi.fn();
    dispose = vi.fn();
    loadAddon = vi.fn();
    focus = focusSpy;
    options: Record<string, unknown> = {};
  }
  return { Terminal: FakeTerminal };
});
vi.mock("xterm-addon-fit", () => {
  class FakeFitAddon {
    fit = vi.fn();
    dispose = vi.fn();
  }
  return { FitAddon: FakeFitAddon };
});
vi.mock("xterm-addon-web-links", () => {
  class FakeWebLinksAddon {
    dispose = vi.fn();
  }
  return { WebLinksAddon: FakeWebLinksAddon };
});

// XtermConsole imports the newer scoped packages (`@xterm/xterm`), a genuinely
// separate module instance from the legacy `xterm` one — both need mocking.
vi.mock("@xterm/xterm", () => {
  class FakeTerminal {
    onData = vi.fn(() => ({ dispose: vi.fn() }));
    onResize = vi.fn(() => ({ dispose: vi.fn() }));
    onSelectionChange = vi.fn(() => ({ dispose: vi.fn() }));
    attachCustomKeyEventHandler = vi.fn();
    getSelection = vi.fn(() => "");
    open = vi.fn();
    write = vi.fn();
    reset = vi.fn();
    dispose = vi.fn();
    loadAddon = vi.fn();
    focus = focusSpy;
    options: Record<string, unknown> = {};
  }
  return { Terminal: FakeTerminal };
});
vi.mock("@xterm/addon-fit", () => {
  class FakeFitAddon {
    fit = vi.fn();
    dispose = vi.fn();
  }
  return { FitAddon: FakeFitAddon };
});
vi.mock("@xterm/xterm/css/xterm.css", () => ({}));

vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn(() => Promise.resolve(() => {})),
}));

vi.mock("@/lib/tauriCommands", () => ({
  startPtyShellSessionCmd: vi.fn().mockResolvedValue("shell-1"),
  startPtyExecSessionCmd: vi.fn().mockResolvedValue("exec-1"),
  startPtyAttachSessionCmd: vi.fn().mockResolvedValue("attach-1"),
  sendPtyStdinCmd: vi.fn().mockResolvedValue(undefined),
  resizePtySessionCmd: vi.fn().mockResolvedValue(undefined),
  terminatePtySessionCmd: vi.fn().mockResolvedValue(undefined),
  listKubeconfigsCmd: vi.fn().mockResolvedValue([]),
}));

import { ShellTab } from "@/components/dock/ShellTab";
import { InteractiveShellModal } from "@/components/Kubernetes/InteractiveShellModal";
import { InteractiveAttachModal } from "@/components/Kubernetes/InteractiveAttachModal";
import { XtermConsole } from "@/components/Proxmox/XtermConsole";

beforeEach(() => {
  vi.clearAllMocks();
  focusSpy.mockClear();
  // jsdom has no WebSocket; XtermConsole opens one on mount.
  (globalThis as unknown as { WebSocket: unknown }).WebSocket = class {
    binaryType = "arraybuffer";
    onopen: (() => void) | null = null;
    onclose: (() => void) | null = null;
    onerror: (() => void) | null = null;
    onmessage: (() => void) | null = null;
    readyState = 0;
    send = vi.fn();
    close = vi.fn();
    addEventListener = vi.fn();
    removeEventListener = vi.fn();
  };
});

describe("ShellTab — keyboard focus", () => {
  it("focuses the xterm instance on mount", async () => {
    render(<ShellTab data={{}} />);
    await waitFor(() => expect(focusSpy).toHaveBeenCalled());
  });

  it("refocuses when the terminal body is clicked", async () => {
    render(<ShellTab data={{}} />);
    await waitFor(() => expect(focusSpy).toHaveBeenCalled());
    focusSpy.mockClear();

    fireEvent.mouseDown(screen.getByTestId("shell-tab-surface"));

    expect(focusSpy).toHaveBeenCalled();
  });
});

describe("InteractiveShellModal — keyboard focus", () => {
  it("focuses the xterm instance on mount", async () => {
    render(
      <InteractiveShellModal
        clusterId="c1"
        namespace="default"
        pod="nginx-abc"
        container="nginx"
        onClose={() => {}}
      />
    );
    await waitFor(() => expect(focusSpy).toHaveBeenCalled());
  });
});

describe("InteractiveAttachModal — keyboard focus", () => {
  it("focuses the xterm instance on mount", async () => {
    render(
      <InteractiveAttachModal
        clusterId="c1"
        namespace="default"
        pod="nginx-abc"
        container="nginx"
        onClose={() => {}}
      />
    );
    await waitFor(() => expect(focusSpy).toHaveBeenCalled());
  });
});

describe("XtermConsole — keyboard focus", () => {
  it("focuses the xterm instance on mount", async () => {
    render(
      <XtermConsole
        session={{ kind: "xtermjs", localUrl: "ws://127.0.0.1:1/x", node: "vmhost1" } as never}
      />
    );
    await waitFor(() => expect(focusSpy).toHaveBeenCalled());
  });
});
