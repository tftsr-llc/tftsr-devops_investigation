// Copyright (c) 2025 Shaun Arman
// MIT License - see LICENSE file for details

// Team activity page (Phase 7, TEAM_AUDIT). Opt-in LAN sharing of the audit
// trail + incident history with same-team installs. Peer data is read-only.

import { useCallback, useEffect, useState } from "react";
import { toast } from "sonner";
import {
  Badge,
  Button,
  Card,
  CardContent,
  CardDescription,
  CardHeader,
  CardTitle,
  Input,
  Label,
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
  Tabs,
  TabsContent,
  TabsList,
  TabsTrigger,
} from "@/components/ui";
import { RefreshCw, ShieldCheck, Users, Wifi } from "lucide-react";
import { invoke } from "@/lib/invoke";

interface TeamStatus {
  entitled: boolean;
  enabled: boolean;
  running: boolean;
  node_id: string;
  display_name: string;
  fingerprint: string;
}
interface PeerView {
  node_id: string;
  display_name: string;
  fingerprint: string;
  paired: boolean;
  status: string;
  last_error: string;
  online: boolean;
}
interface AuditRecord {
  id: string;
  timestamp: string;
  action: string;
  entity_type: string;
  entity_id: string;
  user_id: string;
  details: string;
}
interface PeerIssue {
  id: string;
  title: string;
  severity: string;
  status: string;
  updated_at: string;
}

const short = (fp: string) => (fp ? fp.slice(0, 12) : "—");

function statusBadge(status: string) {
  const map: Record<string, string> = {
    ok: "bg-green-600",
    syncing: "bg-blue-600",
    paired: "bg-slate-500",
    discovered: "bg-slate-400",
    chain_error: "bg-red-600",
    key_changed: "bg-amber-600",
  };
  return <Badge className={map[status] ?? "bg-slate-500"}>{status.replace("_", " ")}</Badge>;
}

export function TeamPage() {
  const [status, setStatus] = useState<TeamStatus | null>(null);
  const [peers, setPeers] = useState<PeerView[]>([]);
  const [nameDraft, setNameDraft] = useState("");
  const [selected, setSelected] = useState<PeerView | null>(null);
  const [audit, setAudit] = useState<AuditRecord[]>([]);
  const [issues, setIssues] = useState<PeerIssue[]>([]);
  const [busy, setBusy] = useState(false);
  const [tab, setTab] = useState("audit");

  const loadStatus = useCallback(async () => {
    try {
      const s = await invoke<TeamStatus>("team_status");
      setStatus(s);
      setNameDraft((prev) => (prev ? prev : s.display_name));
    } catch (e) {
      toast.error(`Team status failed: ${e}`);
    }
  }, []);

  const loadPeers = useCallback(async () => {
    try {
      setPeers(await invoke<PeerView[]>("team_list_peers"));
    } catch {
      /* not entitled / not enabled — leave empty */
    }
  }, []);

  useEffect(() => {
    loadStatus();
  }, [loadStatus]);

  // Poll the peer list while sharing is on so newly-discovered peers appear.
  useEffect(() => {
    if (!status?.enabled) return;
    loadPeers();
    const t = setInterval(loadPeers, 4000);
    return () => clearInterval(t);
  }, [status?.enabled, loadPeers]);

  const toggleSharing = async (enabled: boolean) => {
    setBusy(true);
    try {
      await invoke("team_set_enabled", { enabled });
      toast.success(enabled ? "Team sharing enabled" : "Team sharing disabled");
      await loadStatus();
      if (enabled) await loadPeers();
      else setPeers([]);
    } catch (e) {
      toast.error(`${e}`);
    } finally {
      setBusy(false);
    }
  };

  const saveName = async () => {
    try {
      await invoke("team_set_display_name", { name: nameDraft });
      toast.success("Display name updated");
      await loadStatus();
    } catch (e) {
      toast.error(`${e}`);
    }
  };

  const pair = async (peer: PeerView) => {
    try {
      const fp = await invoke<string>("team_pair_peer", { nodeId: peer.node_id });
      toast.success(`Paired with ${peer.display_name}. Verify fingerprint: ${short(fp)}`);
      await loadPeers();
    } catch (e) {
      toast.error(`Pairing failed: ${e}`);
    }
  };

  const unpair = async (peer: PeerView) => {
    try {
      await invoke("team_unpair_peer", { nodeId: peer.node_id });
      toast.success(`Unpaired ${peer.display_name}`);
      if (selected?.node_id === peer.node_id) setSelected(null);
      await loadPeers();
    } catch (e) {
      toast.error(`${e}`);
    }
  };

  const openPeer = async (peer: PeerView) => {
    setSelected(peer);
    try {
      const [a, i] = await Promise.all([
        invoke<AuditRecord[]>("team_list_peer_audit", { originNodeId: peer.node_id, limit: 200 }),
        invoke<PeerIssue[]>("team_list_peer_issues", { originNodeId: peer.node_id }),
      ]);
      setAudit(a);
      setIssues(i);
    } catch (e) {
      toast.error(`${e}`);
    }
  };

  const verifyChain = async (peer: PeerView) => {
    try {
      const r = await invoke<{ ok: boolean; verified: number; error: string | null }>(
        "team_verify_peer_chain",
        { originNodeId: peer.node_id },
      );
      if (r.ok) toast.success(`Chain verified — ${r.verified} entries intact`);
      else toast.error(`Chain broken after ${r.verified} entries: ${r.error}`);
    } catch (e) {
      toast.error(`${e}`);
    }
  };

  return (
    <div className="p-6 space-y-6 max-w-5xl mx-auto">
      <div className="flex items-center gap-2">
        <Users className="w-6 h-6" />
        <h1 className="text-2xl font-semibold">Team</h1>
      </div>

      <Card>
        <CardHeader>
          <CardTitle>Shared audit trail</CardTitle>
          <CardDescription>
            Share this install&apos;s audit trail and incident history, read-only, with other
            TRCAA installs on your local network that hold the same Team license. No server, no
            cloud — peer-to-peer over your LAN.
          </CardDescription>
        </CardHeader>
        <CardContent className="space-y-4">
          <div className="flex items-center justify-between">
            <div>
              <div className="font-medium">Sharing is {status?.enabled ? "on" : "off"}</div>
              <div className="text-sm text-muted-foreground">
                {status?.running ? "Discovering peers on the network…" : "Off — you are not discoverable"}
              </div>
            </div>
            <Button
              variant={status?.enabled ? "outline" : "default"}
              disabled={busy}
              onClick={() => toggleSharing(!status?.enabled)}
            >
              {status?.enabled ? "Turn off" : "Turn on"}
            </Button>
          </div>

          <div className="grid gap-2 sm:grid-cols-2">
            <div className="space-y-1">
              <Label htmlFor="team-name">Display name (shown to teammates)</Label>
              <div className="flex gap-2">
                <Input
                  id="team-name"
                  value={nameDraft}
                  onChange={(e) => setNameDraft(e.target.value)}
                  placeholder="e.g. Ada's Mac"
                />
                <Button variant="outline" onClick={saveName}>
                  Save
                </Button>
              </div>
            </div>
            <div className="space-y-1">
              <Label>This device fingerprint</Label>
              <div className="font-mono text-sm p-2 rounded bg-muted" title={status?.fingerprint}>
                {short(status?.fingerprint ?? "")}
              </div>
            </div>
          </div>
        </CardContent>
      </Card>

      <Card>
        <CardHeader className="flex-row items-center justify-between">
          <div>
            <CardTitle>Peers</CardTitle>
            <CardDescription>Same-team installs on your network.</CardDescription>
          </div>
          <Button variant="ghost" size="sm" onClick={loadPeers} title="Refresh">
            <RefreshCw className="w-4 h-4" />
          </Button>
        </CardHeader>
        <CardContent>
          {peers.length === 0 ? (
            <p className="text-sm text-muted-foreground py-4">
              {status?.enabled ? "No teammates found yet." : "Turn on sharing to find teammates."}
            </p>
          ) : (
            <Table>
              <TableHeader>
                <TableRow>
                  <TableHead>Name</TableHead>
                  <TableHead>Fingerprint</TableHead>
                  <TableHead>Status</TableHead>
                  <TableHead className="text-right">Actions</TableHead>
                </TableRow>
              </TableHeader>
              <TableBody>
                {peers.map((p) => (
                  <TableRow key={p.node_id}>
                    <TableCell className="font-medium">
                      <span className="inline-flex items-center gap-1">
                        {p.online && <Wifi className="w-3 h-3 text-green-600" />}
                        {p.display_name || p.node_id.slice(0, 8)}
                      </span>
                    </TableCell>
                    <TableCell className="font-mono text-xs" title={p.fingerprint}>
                      {short(p.fingerprint)}
                    </TableCell>
                    <TableCell>{statusBadge(p.status)}</TableCell>
                    <TableCell className="text-right space-x-2">
                      {!p.paired && (
                        <Button size="sm" disabled={!p.online} onClick={() => pair(p)}>
                          Pair
                        </Button>
                      )}
                      {p.paired && (
                        <>
                          <Button size="sm" variant="outline" onClick={() => openPeer(p)}>
                            View
                          </Button>
                          <Button size="sm" variant="ghost" onClick={() => unpair(p)}>
                            Unpair
                          </Button>
                        </>
                      )}
                    </TableCell>
                  </TableRow>
                ))}
              </TableBody>
            </Table>
          )}
        </CardContent>
      </Card>

      {selected && (
        <Card>
          <CardHeader className="flex-row items-center justify-between">
            <div>
              <CardTitle>{selected.display_name} — read-only</CardTitle>
              <CardDescription>Teammate&apos;s audit trail and incidents.</CardDescription>
            </div>
            <Button variant="outline" size="sm" onClick={() => verifyChain(selected)}>
              <ShieldCheck className="w-4 h-4 mr-1" /> Verify chain
            </Button>
          </CardHeader>
          <CardContent>
            <Tabs value={tab} onValueChange={setTab}>
              <TabsList>
                <TabsTrigger value="audit">Audit ({audit.length})</TabsTrigger>
                <TabsTrigger value="issues">Incidents ({issues.length})</TabsTrigger>
              </TabsList>
              <TabsContent value="audit">
                <Table>
                  <TableHeader>
                    <TableRow>
                      <TableHead>Time</TableHead>
                      <TableHead>Action</TableHead>
                      <TableHead>Entity</TableHead>
                    </TableRow>
                  </TableHeader>
                  <TableBody>
                    {audit.map((a) => (
                      <TableRow key={a.id}>
                        <TableCell className="text-xs whitespace-nowrap">{a.timestamp}</TableCell>
                        <TableCell>{a.action}</TableCell>
                        <TableCell className="text-xs">
                          {a.entity_type} {a.entity_id}
                        </TableCell>
                      </TableRow>
                    ))}
                  </TableBody>
                </Table>
              </TabsContent>
              <TabsContent value="issues">
                <Table>
                  <TableHeader>
                    <TableRow>
                      <TableHead>Title</TableHead>
                      <TableHead>Severity</TableHead>
                      <TableHead>Status</TableHead>
                      <TableHead>Updated</TableHead>
                    </TableRow>
                  </TableHeader>
                  <TableBody>
                    {issues.map((i) => (
                      <TableRow key={i.id}>
                        <TableCell className="font-medium">{i.title}</TableCell>
                        <TableCell>{i.severity}</TableCell>
                        <TableCell>{i.status}</TableCell>
                        <TableCell className="text-xs">{i.updated_at}</TableCell>
                      </TableRow>
                    ))}
                  </TableBody>
                </Table>
              </TabsContent>
            </Tabs>
          </CardContent>
        </Card>
      )}
    </div>
  );
}

export default TeamPage;
