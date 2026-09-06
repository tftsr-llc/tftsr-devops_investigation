// Copyright (c) 2025 Shaun Arman
// MIT License - see LICENSE file for details

// Global SSH jump/bastion server settings. Any SSH tunnel elsewhere in the
// app (DB SSH tunnels, RDP/VNC SSH tunnels) may opt in to routing through
// this host first -- see `remote::jump_server` / `remote::ssh_tunnel`'s
// connect_via chaining on the backend.

import { useCallback, useEffect, useState } from "react";
import { toast } from "sonner";
import {
  Button,
  Card,
  CardContent,
  CardDescription,
  CardHeader,
  CardTitle,
  Input,
  Label,
  Switch,
} from "@/components/ui";
import { Network, PlugZap } from "lucide-react";
import { invoke } from "@/lib/invoke";
import type { JumpServerConfigView, JumpServerSaveInput } from "@/lib/tauriCommands";

interface Form {
  enabled: boolean;
  hostname: string;
  port: number;
  username: string;
  password: string;
  privateKeyPath: string;
  privateKeyData: string;
  keyPassphrase: string;
}

const emptyForm: Form = {
  enabled: false,
  hostname: "",
  port: 22,
  username: "",
  password: "",
  privateKeyPath: "",
  privateKeyData: "",
  keyPassphrase: "",
};

/**
 * Clamp/validate a port value before sending it to the backend.
 * `Number("")` is `0`, and `Number("abc")` is `NaN` -- both were
 * previously sent verbatim (SUGGESTION H in the PR review). Falls back to
 * the default SSH port 22 when the input isn't a valid integer in the
 * 1..=65535 range.
 */
function clampPort(value: number | string): number {
  const n = Math.trunc(Number(value));
  if (!Number.isFinite(n) || n < 1 || n > 65535) {
    return 22;
  }
  return n;
}

export function JumpServerSettings() {
  const [config, setConfig] = useState<JumpServerConfigView | null>(null);
  const [form, setForm] = useState<Form>(emptyForm);
  const [busy, setBusy] = useState(false);

  const load = useCallback(async () => {
    try {
      const cfg = await invoke<JumpServerConfigView | null>("load_jump_server_config");
      setConfig(cfg);
      setForm((f) => ({
        ...f,
        enabled: cfg?.enabled ?? false,
        hostname: cfg?.hostname ?? "",
        port: cfg?.port ?? 22,
        username: cfg?.username ?? "",
        privateKeyPath: cfg?.private_key_path ?? "",
        // Secrets are never returned by the backend (only has_* booleans) --
        // these always start blank so a blank field means "leave unchanged"
        // on save, never "here is the previously-saved secret".
        password: "",
        privateKeyData: "",
        keyPassphrase: "",
      }));
    } catch (e) {
      toast.error(`${e}`);
    }
  }, []);

  useEffect(() => {
    load();
  }, [load]);

  const set = <K extends keyof Form>(k: K, v: Form[K]) => setForm((f) => ({ ...f, [k]: v }));

  const buildSaveInput = (): JumpServerSaveInput => ({
    enabled: form.enabled,
    hostname: form.hostname,
    port: clampPort(form.port),
    username: form.username,
    // Omit (undefined) rather than send "" when the user didn't touch a
    // secret field, so the backend's "unchanged unless specified" sentinel
    // semantics (merge_secrets) leave the stored secret alone.
    password: form.password === "" ? undefined : form.password,
    private_key_path: form.privateKeyPath,
    private_key_data: form.privateKeyData === "" ? undefined : form.privateKeyData,
    key_passphrase: form.keyPassphrase === "" ? undefined : form.keyPassphrase,
  });

  const save = async () => {
    setBusy(true);
    try {
      await invoke("save_jump_server_config", { input: buildSaveInput() });
      toast.success("Jump server configuration saved");
      await load();
    } catch (e) {
      toast.error(`${e}`);
    } finally {
      setBusy(false);
    }
  };

  const test = async () => {
    setBusy(true);
    try {
      const message = await invoke<string>("test_jump_server_connection");
      toast.success(message);
    } catch (e) {
      toast.error(`${e}`);
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="p-6 space-y-6 max-w-3xl mx-auto">
      <div className="flex items-center gap-2">
        <Network className="w-6 h-6" />
        <h1 className="text-2xl font-semibold">Global Jump Server</h1>
      </div>

      <Card>
        <CardHeader>
          <CardTitle>SSH Bastion Host</CardTitle>
          <CardDescription>
            Configure an optional global SSH jump/bastion server. DB SSH tunnels and RDP/VNC SSH
            tunnels elsewhere in the app can opt in to routing through this host first, without
            reconfiguring each connection individually.
          </CardDescription>
        </CardHeader>
        <CardContent className="space-y-4">
          <div className="grid gap-3 sm:grid-cols-2">
            <div className="space-y-1">
              <Label htmlFor="jump-hostname">Host</Label>
              <Input
                id="jump-hostname"
                value={form.hostname}
                onChange={(e) => set("hostname", e.target.value)}
                placeholder="bastion.acme.internal"
              />
            </div>
            <div className="space-y-1">
              <Label htmlFor="jump-port">Port</Label>
              <Input
                id="jump-port"
                type="number"
                min={1}
                max={65535}
                value={form.port}
                onChange={(e) => set("port", Number(e.target.value))}
              />
            </div>
            <div className="space-y-1">
              <Label htmlFor="jump-username">Username</Label>
              <Input
                id="jump-username"
                value={form.username}
                onChange={(e) => set("username", e.target.value)}
                placeholder="jumpuser"
              />
            </div>
            <div className="space-y-1">
              <Label htmlFor="jump-password">Password</Label>
              <Input
                id="jump-password"
                type="password"
                value={form.password}
                onChange={(e) => set("password", e.target.value)}
                placeholder={config?.has_password ? "•••••• (unchanged)" : ""}
              />
            </div>
            <div className="space-y-1">
              <Label htmlFor="jump-key-path">Private key path</Label>
              <Input
                id="jump-key-path"
                value={form.privateKeyPath}
                onChange={(e) => set("privateKeyPath", e.target.value)}
                placeholder="/home/user/.ssh/id_ed25519"
              />
            </div>
            <div className="space-y-1">
              <Label htmlFor="jump-key-passphrase">Key passphrase</Label>
              <Input
                id="jump-key-passphrase"
                type="password"
                value={form.keyPassphrase}
                onChange={(e) => set("keyPassphrase", e.target.value)}
                placeholder={config?.has_key_passphrase ? "•••••• (unchanged)" : ""}
              />
            </div>
            <div className="space-y-1 sm:col-span-2">
              <Label htmlFor="jump-key-data">Private key data (PEM, in-memory)</Label>
              <Input
                id="jump-key-data"
                type="password"
                value={form.privateKeyData}
                onChange={(e) => set("privateKeyData", e.target.value)}
                placeholder={config?.has_private_key_data ? "•••••• (unchanged)" : ""}
              />
            </div>
          </div>

          <label className="flex items-center gap-2 text-sm">
            <Switch
              aria-label="Enable global jump server"
              checked={form.enabled}
              onCheckedChange={(checked) => set("enabled", checked)}
            />
            Enable global jump server
          </label>

          <div className="flex gap-2">
            <Button variant="outline" disabled={busy} onClick={test}>
              <PlugZap className="w-4 h-4 mr-1" /> Test saved connection
            </Button>
            <Button disabled={busy} onClick={save}>
              Save
            </Button>
          </div>
        </CardContent>
      </Card>
    </div>
  );
}

export default JumpServerSettings;
