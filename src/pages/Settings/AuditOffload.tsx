// Copyright (c) 2025 Shaun Arman
// MIT License - see LICENSE file for details

// Enterprise audit offload (Phase 8, AUDIT_OFFLOAD). Configure a customer
// PostgreSQL target and continuously mirror the audit trail + incident history.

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
} from "@/components/ui";
import { Database, PlugZap } from "lucide-react";
import { invoke } from "@/lib/invoke";

interface OffloadStatus {
  entitled: boolean;
  enabled: boolean;
  configured: boolean;
  running: boolean;
  target: string;
  require_tls: boolean;
  offload_audit: boolean;
  offload_issues: boolean;
  schema_name: string;
  host: string;
  port: number;
  dbname: string;
  username: string;
  last_error: string;
  last_success_at: string;
}

interface Form {
  host: string;
  port: number;
  dbname: string;
  username: string;
  password: string;
  requireTls: boolean;
  offloadAudit: boolean;
  offloadIssues: boolean;
  schemaName: string;
}

const emptyForm: Form = {
  host: "",
  port: 5432,
  dbname: "",
  username: "",
  password: "",
  requireTls: true,
  offloadAudit: true,
  offloadIssues: true,
  schemaName: "trcaa_offload",
};

export function AuditOffloadSettings() {
  const [status, setStatus] = useState<OffloadStatus | null>(null);
  const [form, setForm] = useState<Form>(emptyForm);
  const [busy, setBusy] = useState(false);

  const load = useCallback(async () => {
    try {
      const s = await invoke<OffloadStatus>("offload_status");
      setStatus(s);
      setForm((f) => ({
        ...f,
        host: s.host,
        port: s.port || 5432,
        dbname: s.dbname,
        username: s.username,
        requireTls: s.require_tls,
        offloadAudit: s.offload_audit,
        offloadIssues: s.offload_issues,
        schemaName: s.schema_name || "trcaa_offload",
        password: "", // never returned; blank keeps the saved one
      }));
    } catch (e) {
      toast.error(`${e}`);
    }
  }, []);

  useEffect(() => {
    load();
  }, [load]);

  const configArgs = () => ({
    host: form.host,
    port: Number(form.port),
    dbname: form.dbname,
    username: form.username,
    password: form.password,
    requireTls: form.requireTls,
    offloadAudit: form.offloadAudit,
    offloadIssues: form.offloadIssues,
    schemaName: form.schemaName,
  });

  const test = async () => {
    setBusy(true);
    try {
      await invoke("offload_test_connection", { config: configArgs() });
      toast.success("Connection OK — schema is present and writable");
    } catch (e) {
      toast.error(`Connection failed: ${e}`);
    } finally {
      setBusy(false);
    }
  };

  const save = async () => {
    setBusy(true);
    try {
      await invoke("offload_save_config", { config: configArgs() });
      toast.success("Offload configuration saved");
      await load();
    } catch (e) {
      toast.error(`${e}`);
    } finally {
      setBusy(false);
    }
  };

  const toggleEnabled = async (enabled: boolean) => {
    setBusy(true);
    try {
      await invoke("offload_set_enabled", { enabled });
      toast.success(enabled ? "Offload enabled" : "Offload disabled");
      await load();
    } catch (e) {
      toast.error(`${e}`);
    } finally {
      setBusy(false);
    }
  };

  const set = <K extends keyof Form>(k: K, v: Form[K]) => setForm((f) => ({ ...f, [k]: v }));

  return (
    <div className="p-6 space-y-6 max-w-3xl mx-auto">
      <div className="flex items-center gap-2">
        <Database className="w-6 h-6" />
        <h1 className="text-2xl font-semibold">Audit Offload</h1>
      </div>

      <Card>
        <CardHeader>
          <CardTitle>Customer PostgreSQL</CardTitle>
          <CardDescription>
            Continuously mirror this install&apos;s audit trail and incident history to your own
            PostgreSQL, append-only and over TLS, with the audit hash chain preserved for
            server-side verification. Local operation is never affected.
          </CardDescription>
        </CardHeader>
        <CardContent className="space-y-4">
          <div className="grid gap-3 sm:grid-cols-2">
            <div className="space-y-1">
              <Label htmlFor="host">Host</Label>
              <Input id="host" value={form.host} onChange={(e) => set("host", e.target.value)} placeholder="pg.acme.internal" />
            </div>
            <div className="space-y-1">
              <Label htmlFor="port">Port</Label>
              <Input id="port" type="number" value={form.port} onChange={(e) => set("port", Number(e.target.value))} />
            </div>
            <div className="space-y-1">
              <Label htmlFor="dbname">Database</Label>
              <Input id="dbname" value={form.dbname} onChange={(e) => set("dbname", e.target.value)} placeholder="compliance" />
            </div>
            <div className="space-y-1">
              <Label htmlFor="schema">Schema</Label>
              <Input id="schema" value={form.schemaName} onChange={(e) => set("schemaName", e.target.value)} />
            </div>
            <div className="space-y-1">
              <Label htmlFor="username">Username</Label>
              <Input id="username" value={form.username} onChange={(e) => set("username", e.target.value)} placeholder="trcaa_writer" />
            </div>
            <div className="space-y-1">
              <Label htmlFor="password">Password</Label>
              <Input
                id="password"
                type="password"
                value={form.password}
                onChange={(e) => set("password", e.target.value)}
                placeholder={status?.configured ? "•••••• (unchanged)" : ""}
              />
            </div>
          </div>

          <div className="flex flex-wrap gap-4 text-sm">
            <label className="flex items-center gap-2">
              <input type="checkbox" checked={form.requireTls} onChange={(e) => set("requireTls", e.target.checked)} />
              Require TLS
            </label>
            <label className="flex items-center gap-2">
              <input type="checkbox" checked={form.offloadAudit} onChange={(e) => set("offloadAudit", e.target.checked)} />
              Offload audit trail
            </label>
            <label className="flex items-center gap-2">
              <input type="checkbox" checked={form.offloadIssues} onChange={(e) => set("offloadIssues", e.target.checked)} />
              Offload incident history
            </label>
          </div>

          <div className="flex gap-2">
            <Button variant="outline" disabled={busy} onClick={test}>
              <PlugZap className="w-4 h-4 mr-1" /> Test connection
            </Button>
            <Button disabled={busy} onClick={save}>
              Save
            </Button>
          </div>
        </CardContent>
      </Card>

      <Card>
        <CardHeader className="flex-row items-center justify-between">
          <div>
            <CardTitle>Offload {status?.enabled ? "enabled" : "disabled"}</CardTitle>
            <CardDescription>
              {status?.running ? "Worker is running." : "Worker is stopped."}
              {status?.last_success_at ? ` Last success: ${status.last_success_at}.` : ""}
              {status?.last_error ? ` Last error: ${status.last_error}` : ""}
            </CardDescription>
          </div>
          <Button
            variant={status?.enabled ? "outline" : "default"}
            disabled={busy || !status?.configured}
            onClick={() => toggleEnabled(!status?.enabled)}
          >
            {status?.enabled ? "Disable" : "Enable"}
          </Button>
        </CardHeader>
      </Card>
    </div>
  );
}

export default AuditOffloadSettings;
