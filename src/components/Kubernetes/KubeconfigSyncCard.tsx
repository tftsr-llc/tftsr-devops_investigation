import { useEffect, useState } from "react";
import { FolderSync } from "lucide-react";
import { open } from "@tauri-apps/plugin-dialog";
import { Button, Card, CardHeader, CardTitle, CardContent } from "@/components/ui";
import {
  getKubeconfigSyncSettingsCmd,
  setKubeconfigWatchDirCmd,
  setKubeconfigVerifyCertificatesCmd,
  syncKubeconfigsCmd,
  type KubeconfigSyncSettings,
} from "@/lib/tauriCommands";

interface KubeconfigSyncCardProps {
  /** Called after an action that may have changed the list of kubeconfigs. */
  onChanged: () => void;
}

/** Automatic kubeconfig import and certificate verification settings. */
export function KubeconfigSyncCard({ onChanged }: KubeconfigSyncCardProps) {
  const [settings, setSettings] = useState<KubeconfigSyncSettings | null>(null);
  const [status, setStatus] = useState("");
  const [busy, setBusy] = useState(false);

  const reload = async () => setSettings(await getKubeconfigSyncSettingsCmd());

  useEffect(() => {
    reload().catch((err) => setStatus(String(err)));
  }, []);

  const run = async (action: () => Promise<string | void>) => {
    setBusy(true);
    setStatus("");
    try {
      setStatus((await action()) ?? "");
      await reload();
      onChanged();
    } catch (err) {
      setStatus(String(err));
    } finally {
      setBusy(false);
    }
  };

  const chooseFolder = () =>
    run(async () => {
      const dir = await open({ directory: true, multiple: false });
      if (typeof dir === "string") await setKubeconfigWatchDirCmd(dir);
    });

  const rescan = () =>
    run(async () => {
      const { added, updated, removed } = await syncKubeconfigsCmd();
      return `${added} added, ${updated} updated, ${removed} removed`;
    });

  return (
    <Card>
      <CardHeader>
        <CardTitle className="flex items-center gap-2">
          <FolderSync className="h-5 w-5" />
          Automatic Import
        </CardTitle>
      </CardHeader>
      <CardContent className="space-y-4 text-sm">
        <p className="text-muted-foreground">
          Kubeconfig files in <code>~/.kube/</code> are imported automatically. You can also watch
          one more folder. Imported entries are removed when their file is deleted.
        </p>

        <div className="flex flex-wrap items-center gap-2">
          <span className="font-medium">Watched folder:</span>
          <span className="text-muted-foreground">{settings?.watch_dir ?? "None"}</span>
          <Button variant="outline" size="sm" onClick={chooseFolder} disabled={busy}>
            Choose folder
          </Button>
          {settings?.watch_dir && (
            <Button
              variant="outline"
              size="sm"
              onClick={() => run(() => setKubeconfigWatchDirCmd(null))}
              disabled={busy}
            >
              Stop watching
            </Button>
          )}
          <Button variant="outline" size="sm" onClick={rescan} disabled={busy}>
            Rescan now
          </Button>
        </div>

        <label className="flex items-center gap-2 font-medium">
          <input
            type="checkbox"
            checked={settings?.verify_certificates ?? false}
            disabled={busy || !settings}
            onChange={(e) => {
              const enabled = e.target.checked;
              run(() => setKubeconfigVerifyCertificatesCmd(enabled));
            }}
          />
          Verify cluster certificates
        </label>
        {settings && !settings.verify_certificates && (
          <p className="text-yellow-600">
            Verification is off: connections to your clusters can be intercepted and your
            credentials captured.
          </p>
        )}

        {settings?.verify_certificates && (
          <p className="text-muted-foreground">
            A kubeconfig that sets <code>insecure-skip-tls-verify</code> itself is still not
            verified.
          </p>
        )}

        {status && <p role="status">{status}</p>}
      </CardContent>
    </Card>
  );
}
