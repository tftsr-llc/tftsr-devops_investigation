import { useCallback, useEffect, useState } from "react";
import { Button, Card, CardContent, CardHeader, CardTitle, Input } from "@/components/ui";
import {
  confirmEvidenceHostKeyCmd,
  deleteEvidenceTargetCmd,
  forgetEvidenceHostKeyCmd,
  listEvidenceTargetsCmd,
  saveEvidenceTargetCmd,
  testEvidenceTargetCmd,
  type EvidenceConnectionTest,
  type EvidenceTarget,
  type EvidenceTargetInput,
} from "@/lib/tauriCommands";

const EMPTY: EvidenceTargetInput = {
  id: null,
  name: "",
  hostname: "",
  port: 22,
  username: "",
  os: "linux",
  key_path: null,
  secret: null,
  secret_kind: null,
  jump_target_id: null,
  use_sudo: false,
};

const SELECT = "w-full rounded-md border bg-background px-2 py-2 text-sm";

export default function EvidenceTargets() {
  const [targets, setTargets] = useState<EvidenceTarget[]>([]);
  const [form, setForm] = useState<EvidenceTargetInput>(EMPTY);
  const [tested, setTested] = useState<{ row: string; result: EvidenceConnectionTest } | null>(null);
  const [busy, setBusy] = useState(false);
  const [deleting, setDeleting] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  const refresh = useCallback(async () => {
    setTargets((await listEvidenceTargetsCmd()) ?? []);
  }, []);

  useEffect(() => {
    refresh().catch((e) => setError(String(e)));
  }, [refresh]);

  const attempt = async (action: () => Promise<void>) => {
    setError(null);
    // Any other action disarms a pending delete.
    setDeleting(null);
    setBusy(true);
    try {
      await action();
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  };

  const set = <K extends keyof EvidenceTargetInput>(key: K, value: EvidenceTargetInput[K]) =>
    setForm((f) => ({ ...f, [key]: value }));

  const submit = () =>
    attempt(async () => {
      await saveEvidenceTargetCmd({ ...form, secret: (form.secret_kind && form.secret) || null });
      // A result from before the change could pin a key to the wrong address.
      setTested(null);
      setForm(EMPTY);
      await refresh();
    });

  const edit = (t: EvidenceTarget) => {
    setDeleting(null);
    setForm({
      id: t.id,
      name: t.name,
      hostname: t.hostname,
      port: t.port,
      username: t.username,
      os: t.os,
      key_path: t.key_path,
      secret: null,
      secret_kind: t.secret_kind,
      jump_target_id: t.jump_target_id,
      use_sudo: t.use_sudo,
    });
  };

  const test = (row: string) =>
    attempt(async () => {
      setTested({ row, result: await testEvidenceTargetCmd(row) });
    });

  const trust = (row: string, result: EvidenceConnectionTest) =>
    attempt(async () => {
      await confirmEvidenceHostKeyCmd(result.target_id, result.fingerprint ?? "");
      await refresh();
      setTested({ row, result: await testEvidenceTargetCmd(row) });
    });

  /** Which saved host a result is about: the jump host, if that answered. */
  const hostOf = (id: string) => {
    const t = targets.find((x) => x.id === id);
    return t ? `${t.name} (${t.hostname}:${t.port})` : id;
  };

  const text = (label: string, value: string, onChange: (v: string) => void, type = "text") => (
    <label className="block text-sm space-y-1">
      <span>{label}</span>
      <Input type={type} value={value} onChange={(e) => onChange(e.target.value)} />
    </label>
  );

  return (
    <div className="p-6 space-y-4 overflow-y-auto h-full">
      <div>
        <h1 className="text-2xl font-bold">Evidence Targets</h1>
        <p className="text-muted-foreground">
          Systems evidence can be collected from over SSH. With no password or key saved, your SSH
          agent and default keys are used.
        </p>
      </div>
      {error && <p className="text-destructive text-sm">{error}</p>}

      {targets.map((t) => (
        <Card key={t.id}>
          <CardContent className="pt-6 space-y-2 text-sm">
            <div className="flex items-center justify-between gap-2">
              <span>
                <strong>{t.name}</strong> {t.username}@{t.hostname}:{t.port} ({t.os})
                {t.has_secret && " · secret saved"}
              </span>
              <span className="flex gap-2">
                <Button size="sm" variant="outline" disabled={busy} onClick={() => test(t.id)}>
                  Test
                </Button>
                <Button size="sm" variant="outline" onClick={() => edit(t)}>
                  Edit
                </Button>
                {t.host_key && (
                  <Button
                    size="sm"
                    variant="outline"
                    disabled={busy}
                    onClick={() =>
                      attempt(async () => {
                        await forgetEvidenceHostKeyCmd(t.id);
                        setTested(null);
                        await refresh();
                      })
                    }
                  >
                    Forget saved key
                  </Button>
                )}
                <Button
                  size="sm"
                  variant="destructive"
                  disabled={busy}
                  onClick={() => {
                    if (deleting !== t.id) return setDeleting(t.id);
                    setDeleting(null);
                    void attempt(async () => {
                      await deleteEvidenceTargetCmd(t.id);
                      setTested(null);
                      await refresh();
                    });
                  }}
                >
                  {deleting === t.id ? "Confirm delete" : "Delete"}
                </Button>
              </span>
            </div>
            {tested?.row === t.id && (
              <div className="space-y-1">
                <p>{tested.result.message}</p>
                {tested.result.status === "unknown_host" && (
                  <>
                    <p>
                      Fingerprint of {hostOf(tested.result.target_id)}. Check it against that host
                      before trusting it:{" "}
                      <code className="break-all">{tested.result.fingerprint}</code>
                    </p>
                    <Button size="sm" disabled={busy} onClick={() => trust(t.id, tested.result)}>
                      Trust this key
                    </Button>
                  </>
                )}
              </div>
            )}
          </CardContent>
        </Card>
      ))}

      <Card>
        <CardHeader>
          <CardTitle>{form.id ? "Edit target" : "Add target"}</CardTitle>
        </CardHeader>
        <CardContent className="grid gap-3 md:grid-cols-2">
          {text("Name", form.name, (v) => set("name", v))}
          {text("Host", form.hostname, (v) => set("hostname", v))}
          {text("Port", String(form.port), (v) => set("port", Number(v)), "number")}
          {text("User", form.username, (v) => set("username", v))}
          <label className="block text-sm space-y-1">
            <span>System</span>
            <select
              className={SELECT}
              value={form.os}
              onChange={(e) => set("os", e.target.value as EvidenceTargetInput["os"])}
            >
              <option value="linux">Linux</option>
              <option value="macos">macOS</option>
            </select>
          </label>
          {text("Key file (optional)", form.key_path ?? "", (v) => set("key_path", v || null))}
          <label className="block text-sm space-y-1">
            <span>Saved secret</span>
            <select
              className={SELECT}
              value={form.secret_kind ?? ""}
              onChange={(e) =>
                // A password typed for one kind must not be reused or shown as another.
                setForm((f) => ({
                  ...f,
                  secret: null,
                  secret_kind: (e.target.value || null) as EvidenceTargetInput["secret_kind"],
                }))
              }
            >
              <option value="">None</option>
              <option value="password">Password</option>
              <option value="passphrase">Key passphrase</option>
              <option value="key">Private key</option>
            </select>
          </label>
          {form.secret_kind === "key" ? (
            <label className="block text-sm space-y-1">
              <span>Private key</span>
              <textarea
                className={`${SELECT} font-mono`}
                rows={3}
                value={form.secret ?? ""}
                onChange={(e) => set("secret", e.target.value)}
              />
            </label>
          ) : (
            form.secret_kind &&
            text("Secret", form.secret ?? "", (v) => set("secret", v), "password")
          )}
          {form.id && form.secret_kind && (
            <p className="text-xs text-muted-foreground md:col-span-2">
              Leave the secret blank to keep the saved one. It is dropped if the host, port, kind or
              jump host changes, or the jump host moves.
            </p>
          )}
          <label className="block text-sm space-y-1">
            <span>Jump host</span>
            <select
              className={SELECT}
              value={form.jump_target_id ?? ""}
              onChange={(e) => set("jump_target_id", e.target.value || null)}
            >
              <option value="">None</option>
              {targets
                .filter((t) => t.id !== form.id && !t.jump_target_id)
                .map((t) => (
                  <option key={t.id} value={t.id}>
                    {t.name}
                  </option>
                ))}
            </select>
          </label>
          <label className="flex items-center gap-2 text-sm">
            <input
              type="checkbox"
              checked={form.use_sudo}
              onChange={(e) => set("use_sudo", e.target.checked)}
            />
            Collect with sudo (must not ask for a password)
          </label>
          <div className="flex gap-2 md:col-span-2">
            <Button disabled={busy} onClick={submit}>
              Save target
            </Button>
            {form.id && (
              <Button variant="outline" onClick={() => setForm(EMPTY)}>
                Cancel
              </Button>
            )}
          </div>
        </CardContent>
      </Card>
    </div>
  );
}
