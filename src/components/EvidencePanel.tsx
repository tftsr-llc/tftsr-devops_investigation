import { useCallback, useEffect, useRef, useState } from "react";
import { save } from "@tauri-apps/plugin-dialog";
import { ChevronDown, ChevronRight, Shield } from "lucide-react";
import { Button, Input } from "@/components/ui";
import { useEntitlement } from "@/hooks/useEntitlement";
import { ENTITLEMENTS } from "@/lib/entitlements";
import {
  collectEvidenceCmd,
  exportEvidenceCmd,
  listEvidenceCmd,
  listEvidenceFilesCmd,
  listEvidenceTargetsCmd,
  readEvidenceFileCmd,
  type EvidenceFile,
  type EvidenceRecord,
  type EvidenceTarget,
} from "@/lib/tauriCommands";

const EVIDENCE_COLLECTIONS = ["system", "processes", "network", "persistence", "logins"];

interface Summary {
  permission_denied?: boolean;
  leftover?: string | null;
  error?: string;
  note?: string;
}

function summaryOf(record: EvidenceRecord): Summary {
  try {
    return JSON.parse(record.summary ?? "{}") as Summary;
  } catch {
    return {};
  }
}

function Archive({ record, onSaved }: { record: EvidenceRecord; onSaved: () => void }) {
  const [files, setFiles] = useState<EvidenceFile[] | null>(null);
  const [shown, setShown] = useState<{ name: string; text: string } | null>(null);
  const [error, setError] = useState<string | null>(null);
  const wanted = useRef("");

  const attempt = async (action: () => Promise<void>) => {
    setError(null);
    try {
      await action();
    } catch (e) {
      setError(String(e));
    }
  };

  const download = () =>
    attempt(async () => {
      const path = await save({ defaultPath: `evidence-${record.id}.zip` });
      if (!path) return;
      await exportEvidenceCmd(record.id, path);
      onSaved();
    });

  return (
    <div className="space-y-2">
      <div className="flex gap-2">
        <Button size="sm" variant="outline" onClick={download}>
          Download
        </Button>
        <Button
          size="sm"
          variant="outline"
          onClick={() => attempt(async () => setFiles(await listEvidenceFilesCmd(record.id)))}
        >
          View files
        </Button>
      </div>
      {files && (
        <ul className="max-h-40 overflow-y-auto font-mono text-xs">
          {files.map((f) => (
            <li key={f.name}>
              <button
                className="hover:underline text-left"
                onClick={() =>
                  attempt(async () => {
                    wanted.current = f.name;
                    setShown(null);
                    const text = await readEvidenceFileCmd(record.id, f.name);
                    // A slower read of another file must not replace this one.
                    if (wanted.current === f.name) setShown({ name: f.name, text });
                  })
                }
              >
                {f.name} ({f.size} bytes)
              </button>
            </li>
          ))}
        </ul>
      )}
      {shown && (
        <>
          <h4 className="font-mono text-xs font-semibold break-all">{shown.name}</h4>
          <pre className="max-h-64 overflow-auto rounded bg-muted p-2 text-xs whitespace-pre-wrap">
            {shown.text}
          </pre>
        </>
      )}
      {error && <p className="text-destructive text-xs">{error}</p>}
    </div>
  );
}

/** Evidence collected for an issue, and the form to collect more. */
export function EvidencePanel({ issueId }: { issueId: string }) {
  const { entitled } = useEntitlement(ENTITLEMENTS.AGENTIC);
  const [open, setOpen] = useState(false);
  const [targets, setTargets] = useState<EvidenceTarget[]>([]);
  const [records, setRecords] = useState<EvidenceRecord[]>([]);
  const [targetId, setTargetId] = useState("");
  const [chosen, setChosen] = useState<string[]>([...EVIDENCE_COLLECTIONS]);
  const [reason, setReason] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const refresh = useCallback(async () => {
    try {
      const [t, r] = await Promise.all([listEvidenceTargetsCmd(), listEvidenceCmd(issueId)]);
      setTargets(t ?? []);
      setRecords(r ?? []);
    } catch (e) {
      setError(String(e));
    }
  }, [issueId]);

  useEffect(() => {
    if (open) void refresh();
  }, [open, refresh]);

  const collect = async () => {
    setBusy(true);
    setError(null);
    try {
      await collectEvidenceCmd(
        issueId,
        targetId,
        EVIDENCE_COLLECTIONS.filter((c) => chosen.includes(c)),
        reason,
      );
      setReason("");
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
      await refresh();
    }
  };

  const toggle = (name: string) =>
    setChosen((c) => (c.includes(name) ? c.filter((n) => n !== name) : [...c, name]));

  return (
    <div className="border-b px-6 py-2">
      <button
        className="flex items-center gap-2 text-sm font-medium"
        aria-expanded={open}
        onClick={() => setOpen(!open)}
      >
        {open ? <ChevronDown className="w-4 h-4" /> : <ChevronRight className="w-4 h-4" />}
        <Shield className="w-4 h-4" />
        Forensic evidence
      </button>
      {open && (
        <div className="mt-2 max-h-96 overflow-y-auto space-y-3 text-sm">
          {entitled && (
            <div className="space-y-2">
              <div className="flex flex-wrap items-center gap-3">
                <label className="flex items-center gap-2">
                  Target
                  <select
                    className="rounded-md border bg-background px-2 py-1"
                    value={targetId}
                    onChange={(e) => setTargetId(e.target.value)}
                  >
                    <option value="">Choose a target</option>
                    {targets.map((t) => (
                      <option key={t.id} value={t.id}>
                        {t.name} ({t.username}@{t.hostname})
                      </option>
                    ))}
                  </select>
                </label>
                {EVIDENCE_COLLECTIONS.map((c) => (
                  <label key={c} className="flex items-center gap-1">
                    <input type="checkbox" checked={chosen.includes(c)} onChange={() => toggle(c)} />
                    {c}
                  </label>
                ))}
              </div>
              <div className="flex gap-2">
                <Input
                  aria-label="Reason"
                  placeholder="Why is this being collected?"
                  maxLength={500}
                  value={reason}
                  onChange={(e) => setReason(e.target.value)}
                />
                <Button
                  onClick={collect}
                  disabled={busy || !targetId || !reason.trim() || chosen.length === 0}
                >
                  Collect
                </Button>
              </div>
              {busy && <p className="text-muted-foreground">Collecting. This can take minutes.</p>}
              {targets.length === 0 && (
                <p className="text-muted-foreground">Add a target in Settings, Evidence Targets.</p>
              )}
            </div>
          )}
          {error && <p className="text-destructive">{error}</p>}
          {records.map((record) => {
            const summary = summaryOf(record);
            return (
              <div key={record.id} className="rounded-md border p-2 space-y-1">
                <p>
                  <strong>{record.host}</strong> · {record.status} · {record.created_at} UTC
                  {record.size !== null && ` · ${record.size} bytes`}
                </p>
                <p className="text-muted-foreground">{record.reason}</p>
                {record.sha256 && (
                  <p className="font-mono text-xs break-all">SHA-256 {record.sha256}</p>
                )}
                {summary.permission_denied && (
                  <p className="text-amber-600">
                    Some data is missing: permission was denied on the target.
                  </p>
                )}
                {summary.leftover && (
                  <p className="text-destructive">
                    Remove {summary.leftover} on the target by hand.
                  </p>
                )}
                {(summary.error || summary.note) && (
                  <p className="text-muted-foreground">{summary.error ?? summary.note}</p>
                )}
                {record.sha256 && <Archive record={record} onSaved={refresh} />}
              </div>
            );
          })}
        </div>
      )}
    </div>
  );
}
