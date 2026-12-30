/**
 * Settings > Tiiny in the web edition. When the app runs on a Tiiny it manages
 * that device's models, and a container cannot search the network for one.
 */

import React, { useCallback, useEffect, useState } from "react";
import { RefreshCw } from "lucide-react";
import { Badge, Button, Card, CardContent, CardHeader, CardTitle, Progress } from "@/components/ui";
import type { ProviderConfig, TiinyModel, TiinyStatus } from "@/lib/tauriCommands";
import { useSettingsStore } from "@/stores/settingsStore";
import { useEntitlement } from "@/hooks/useEntitlement";
import { ENTITLEMENTS } from "@/lib/entitlements";
import DevicePage from "../pages/Settings/Tiiny";
import { invoke } from "./core";
import { host } from "./host";

/** How often to re-read the device while a model is loading. */
const LOADING_POLL_MS = 3000;

type Pending = { id: string; action: "load" | "unload" };

function HostModels() {
  const { ai_providers, active_provider, updateProvider, setActiveProvider } = useSettingsStore();
  const { entitled: agenticEntitled } = useEntitlement(ENTITLEMENTS.AGENTIC);
  const index = ai_providers.findIndex((p) => p.provider_type === "tiiny");
  const saved = index >= 0 ? ai_providers[index] : undefined;

  const [status, setStatus] = useState<TiinyStatus | null>(null);
  const [pending, setPending] = useState<Pending | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const run = useCallback(async (task: () => Promise<void>) => {
    setBusy(true);
    setError(null);
    try {
      await task();
    } catch (err) {
      setError(String(err));
    } finally {
      setBusy(false);
    }
  }, []);

  const read = useCallback(async () => {
    if (!saved) return;
    setStatus(await invoke<TiinyStatus>("get_tiiny_status", { providerConfig: saved }));
    // The server ignores the address and key in the config.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [saved?.name]);

  useEffect(() => {
    void run(read);
  }, [run, read]);

  const loading = status?.models.some((m) => m.state === "loading") ?? false;
  useEffect(() => {
    if (!loading) return;
    const timer = setTimeout(() => {
      read().catch((err) => setError(String(err)));
    }, LOADING_POLL_MS);
    return () => clearTimeout(timer);
  }, [loading, status, read]);

  const confirm = () => {
    if (!pending) return;
    const { id, action } = pending;
    setPending(null);
    void run(async () => {
      await invoke(`${action}_tiiny_model`, { providerConfig: saved, modelId: id });
      await read();
    });
  };

  const chatWith = (model: TiinyModel) =>
    run(async () => {
      if (!saved) return;
      const config: ProviderConfig = {
        ...saved,
        model: model.id,
        supports_tool_calling: agenticEntitled && model.supports_tools,
      };
      await invoke("save_ai_provider", { provider: config });
      updateProvider(index, config);
      setActiveProvider(config.name);
    });

  // "default" lets the Tiiny choose, which is unambiguous with one model loaded.
  const running = status?.models.filter((m) => m.state === "running") ?? [];
  const inUse = (model: TiinyModel) =>
    active_provider === saved?.name &&
    model.state === "running" &&
    (saved?.model === model.id || (saved?.model === "default" && running.length === 1));

  return (
    <div className="px-6 pt-8 pb-6 space-y-6">
      <div>
        <h1 className="text-3xl font-bold">Tiiny</h1>
        <p className="text-muted-foreground mt-1">
          This app runs on your Tiiny and uses its models. Download new ones in TiinyOS.
        </p>
      </div>

      {error && <div className="rounded-md bg-destructive/10 text-destructive p-3 text-sm">{error}</div>}
      {!saved && <p className="text-sm">No Tiiny provider. Reload the page to restore it.</p>}

      <Card>
        <CardHeader>
          <div className="flex items-center justify-between">
            <CardTitle>Models</CardTitle>
            <Button size="sm" variant="ghost" onClick={() => void run(read)} disabled={busy}>
              <RefreshCw className="w-4 h-4 mr-2" />
              Refresh
            </Button>
          </div>
        </CardHeader>
        <CardContent className="space-y-3">
          {status && (
            <>
              <p className="text-xs text-muted-foreground">
                NPU memory used: {status.npu_used} of {status.npu_total}
              </p>
              <Progress value={status.npu_used} max={status.npu_total} />
              {status.models.length === 0 && <p className="text-sm">No chat models downloaded yet.</p>}
            </>
          )}
          {status?.models.map((model) => (
            <div key={model.id} className="rounded-md border p-3 space-y-2">
              <div className="flex items-center justify-between gap-2">
                <div>
                  <p className="text-sm font-medium">{model.name}</p>
                  <p className="text-xs text-muted-foreground">Needs {model.npu_usage} NPU units</p>
                </div>
                <div className="flex items-center gap-2">
                  <Badge variant="secondary">{model.state}</Badge>
                  {inUse(model) ? (
                    <Badge>In use</Badge>
                  ) : (
                    model.state === "running" && (
                      <Button size="sm" onClick={() => void chatWith(model)} disabled={busy}>
                        Use for chat
                      </Button>
                    )
                  )}
                  <Button
                    size="sm"
                    variant="outline"
                    disabled={busy}
                    onClick={() =>
                      setPending({
                        id: model.id,
                        action: model.state === "downloaded" ? "load" : "unload",
                      })
                    }
                  >
                    {model.state === "downloaded" ? "Load" : "Unload"}
                  </Button>
                </div>
              </div>
              {pending?.id === model.id && (
                <div className="flex items-center justify-between gap-2 text-sm">
                  <span>
                    {pending.action === "load"
                      ? "Tiiny may unload other models to make room, interrupting their requests."
                      : "Requests this model is serving will be interrupted."}
                  </span>
                  <div className="flex gap-2">
                    <Button size="sm" onClick={confirm}>
                      Confirm {pending.action}
                    </Button>
                    <Button size="sm" variant="ghost" onClick={() => setPending(null)}>
                      Cancel
                    </Button>
                  </div>
                </div>
              )}
            </div>
          ))}
        </CardContent>
      </Card>
    </div>
  );
}

export default function TiinyPage() {
  return host.tiinyGateway ? <HostModels /> : <DevicePage />;
}
