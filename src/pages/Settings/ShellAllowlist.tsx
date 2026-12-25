import { useCallback, useEffect, useState } from 'react';
import { ListChecks } from 'lucide-react';
import { Button, Card, CardHeader, CardTitle, CardContent, Badge } from '@/components/ui';
import {
  listShellAllowlistCmd,
  addShellAllowlistEntryCmd,
  removeShellAllowlistEntryCmd,
  type ShellAllowlistEntry,
  type ShellAllowlistKind,
} from '@/lib/tauriCommands';

export default function ShellAllowlist() {
  const [entries, setEntries] = useState<ShellAllowlistEntry[]>([]);
  const [loadError, setLoadError] = useState('');
  const [kind, setKind] = useState<ShellAllowlistKind>('command');
  const [pattern, setPattern] = useState('');
  const [persistent, setPersistent] = useState(true);
  const [addError, setAddError] = useState('');
  const [busy, setBusy] = useState(false);

  const reload = useCallback(async () => {
    try {
      setEntries(await listShellAllowlistCmd());
      setLoadError('');
    } catch (err) {
      setLoadError(String(err));
    }
  }, []);

  useEffect(() => {
    reload();
  }, [reload]);

  const handleAdd = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!pattern.trim()) return;
    setBusy(true);
    setAddError('');
    try {
      await addShellAllowlistEntryCmd(kind, pattern.trim(), persistent);
      setPattern('');
      await reload();
    } catch (err) {
      setAddError(String(err));
    } finally {
      setBusy(false);
    }
  };

  const handleRemove = async (id: string) => {
    try {
      await removeShellAllowlistEntryCmd(id);
      await reload();
    } catch (err) {
      setLoadError(String(err));
    }
  };

  return (
    <Card>
      <CardHeader>
        <CardTitle className="flex items-center gap-2">
          <ListChecks className="h-5 w-5" />
          Approved Commands
        </CardTitle>
      </CardHeader>
      <CardContent className="space-y-4">
        <div className="text-sm text-muted-foreground space-y-1">
          <p>
            Commands on this list run without asking for approval. Destructive (Tier 3) commands
            can never be allowed.
          </p>
          <ul className="list-disc list-inside text-xs space-y-1">
            <li>Exact: this precise command line only.</li>
            <li>
              Command: any use of a vetted command and subcommand (for example{' '}
              <code className="font-mono">kubectl rollout</code> with any arguments), only when the
              command has no other risk flags and does not change the cluster or identity. Other
              programs can only be allowed as an exact line.
            </li>
            <li>Compound commands (pipes, &amp;&amp;, ;) are checked part by part.</li>
            <li>
              Session entries are forgotten when the app closes. Always entries persist until you
              remove them here.
            </li>
            <li>The AI assistant cannot edit this list.</li>
          </ul>
        </div>

        {loadError && (
          <div role="alert" className="rounded-lg border border-red-300 bg-red-50 p-3 text-sm text-red-800">
            {loadError}
          </div>
        )}

        {entries.length === 0 ? (
          <p className="text-sm text-muted-foreground text-center py-4">
            No approved commands yet
          </p>
        ) : (
          <table className="w-full text-sm" aria-label="Approved commands">
            <thead>
              <tr className="text-left text-xs text-muted-foreground border-b">
                <th className="py-2 pr-2">Kind</th>
                <th className="py-2 pr-2">Pattern</th>
                <th className="py-2 pr-2">Applies to</th>
                <th className="py-2 pr-2">Scope</th>
                <th className="py-2 pr-2">Uses</th>
                <th className="py-2 pr-2">Last used</th>
                <th className="py-2" />
              </tr>
            </thead>
            <tbody>
              {entries.map((entry) => (
                <tr key={entry.id} className="border-b last:border-0">
                  <td className="py-2 pr-2 capitalize">{entry.kind}</td>
                  <td className="py-2 pr-2">
                    <code className="font-mono break-all">{entry.pattern}</code>
                  </td>
                  <td className="py-2 pr-2 text-xs break-all">
                    {entry.context === '*' ? 'Anywhere' : entry.context}
                  </td>
                  <td className="py-2 pr-2">
                    <Badge
                      className={
                        entry.persistent
                          ? 'bg-green-100 text-green-700 border-green-300'
                          : 'bg-blue-100 text-blue-700 border-blue-300'
                      }
                    >
                      {entry.persistent ? 'Always' : 'Session'}
                    </Badge>
                  </td>
                  <td className="py-2 pr-2 tabular-nums">{entry.use_count}</td>
                  <td className="py-2 pr-2 text-xs text-muted-foreground">
                    {entry.last_used_at ? new Date(entry.last_used_at).toLocaleString() : 'Never'}
                  </td>
                  <td className="py-2 text-right">
                    <Button
                      variant="outline"
                      size="sm"
                      onClick={() => handleRemove(entry.id)}
                      aria-label={`Remove ${entry.pattern}`}
                    >
                      Remove
                    </Button>
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        )}

        <form onSubmit={handleAdd} className="space-y-2 pt-2 border-t">
          <div className="flex flex-col sm:flex-row gap-2">
            <select
              aria-label="Entry kind"
              value={kind}
              onChange={(e) => setKind(e.target.value as ShellAllowlistKind)}
              className="rounded-md border bg-background px-2 py-1.5 text-sm"
            >
              <option value="command">Command (any arguments)</option>
              <option value="exact">Exact command line</option>
            </select>
            <input
              aria-label="Command pattern"
              value={pattern}
              onChange={(e) => setPattern(e.target.value)}
              placeholder={kind === 'command' ? 'kubectl rollout' : 'kubectl rollout restart deploy/web'}
              className="flex-1 rounded-md border bg-background px-2 py-1.5 text-sm font-mono"
            />
            <Button type="submit" disabled={busy || !pattern.trim()}>
              Add
            </Button>
          </div>
          <label className="flex items-center gap-2 text-sm">
            <input
              type="checkbox"
              checked={persistent}
              onChange={(e) => setPersistent(e.target.checked)}
            />
            Persist across restarts
          </label>
          {addError && (
            <div role="alert" className="text-sm text-red-700">
              {addError}
            </div>
          )}
        </form>
      </CardContent>
    </Card>
  );
}
