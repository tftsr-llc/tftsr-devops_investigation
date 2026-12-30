import React, { useCallback, useEffect, useRef, useState } from "react";
import { RefreshCw, Search } from "lucide-react";
import {
  Card,
  CardHeader,
  CardTitle,
  CardContent,
  Button,
  Input,
  Label,
  Badge,
  Progress,
} from "@/components/ui";
import {
  discoverTiinyCmd,
  identifyTiinyCmd,
  getTiinyStatusCmd,
  loadTiinyModelCmd,
  unloadTiinyModelCmd,
  saveAiProviderCmd,
  type ProviderConfig,
  type TiinyDevice,
  type TiinyModel,
  type TiinyStatus,
} from "@/lib/tauriCommands";
import { useSettingsStore } from "@/stores/settingsStore";
import { useEntitlement } from "@/hooks/useEntitlement";
import { ENTITLEMENTS } from "@/lib/entitlements";

/** How often to re-read the device while a model is loading. */
const LOADING_POLL_MS = 3000;

type Selected = Pick<TiinyDevice, "address" | "device_id">;
type Pending = { id: string; action: "load" | "unload" };

export default function Tiiny() {
  const { ai_providers, addProvider, updateProvider, setActiveProvider } = useSettingsStore();
  const { entitled: agenticEntitled } = useEntitlement(ENTITLEMENTS.AGENTIC);
  const savedIndex = ai_providers.findIndex((p) => p.provider_type === "tiiny");
  const saved = savedIndex >= 0 ? ai_providers[savedIndex] : undefined;

  // Saving under another provider's name would replace it and its key.
  const takenNames = new Set(ai_providers.map((p) => p.name));
  let name = saved?.name ?? "Tiiny";
  for (let n = 2; !saved && takenNames.has(name); n++) name = `Tiiny ${n}`;

  // Only the newest status request may update the page. A slow earlier poll,
  // or one for a device that is no longer selected, is dropped.
  const latestRequest = useRef(0);

  const [devices, setDevices] = useState<TiinyDevice[]>([]);
  const [address, setAddress] = useState("");
  const [selected, setSelected] = useState<Selected | null>(null);
  const [apiKey, setApiKey] = useState("");
  const [status, setStatus] = useState<TiinyStatus | null>(null);
  const [pending, setPending] = useState<Pending | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);

  const configFor = useCallback(
    (device: Selected, key: string, model = ""): ProviderConfig => ({
      name,
      provider_type: "tiiny",
      api_url: `http://${device.address}`,
      api_key: key,
      device_id: device.device_id,
      model,
    }),
    [name]
  );

  const run = useCallback(async (task: () => Promise<void>) => {
    setBusy(true);
    setError(null);
    setNotice(null);
    try {
      await task();
    } catch (err) {
      setError(String(err));
    } finally {
      setBusy(false);
    }
  }, []);

  const refresh = useCallback(
    async (device: Selected, key: string) => {
      const request = ++latestRequest.current;
      const next = await getTiinyStatusCmd(configFor(device, key));
      if (latestRequest.current === request) setStatus(next);
    },
    [configFor]
  );

  // Reconnect to the device confirmed earlier, once the providers have loaded.
  const savedUrl = saved?.api_url;
  useEffect(() => {
    if (!saved?.device_id) return;
    const device = {
      address: saved.api_url.replace(/^http:\/\//, ""),
      device_id: saved.device_id,
    };
    setSelected(device);
    setApiKey(saved.api_key);
    run(() => refresh(device, saved.api_key));
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [savedUrl, saved?.device_id]);

  const loading = status?.models.some((m) => m.state === "loading") ?? false;
  useEffect(() => {
    if (!loading || !selected) return;
    const timer = setTimeout(() => {
      refresh(selected, apiKey).catch((err) => setError(String(err)));
    }, LOADING_POLL_MS);
    return () => clearTimeout(timer);
  }, [loading, status, selected, apiKey, refresh]);

  const find = () =>
    run(async () => {
      const found = await discoverTiinyCmd();
      setDevices(found);
      if (found.length === 0) {
        setNotice("No Tiiny found. Enter its IP address instead.");
      }
    });

  const check = () =>
    run(async () => {
      setDevices([await identifyTiinyCmd(address)]);
    });

  const choose = (device: TiinyDevice) => {
    // A key is only ever carried over to the exact device and address it was
    // typed for.
    if (device.device_id !== selected?.device_id || device.address !== selected?.address) {
      setApiKey("");
    }
    latestRequest.current++;
    setSelected({ address: device.address, device_id: device.device_id });
    setStatus(null);
    setError(null);
  };

  const connect = () => {
    if (selected) run(() => refresh(selected, apiKey));
  };

  const confirm = () => {
    if (!selected || !pending) return;
    const { id, action } = pending;
    setPending(null);
    run(async () => {
      const command = action === "load" ? loadTiinyModelCmd : unloadTiinyModelCmd;
      await command(configFor(selected, apiKey), id);
      await refresh(selected, apiKey);
    });
  };

  const chatWith = (model: TiinyModel) => {
    if (!selected) return;
    run(async () => {
      const config: ProviderConfig = {
        ...configFor(selected, apiKey, model.id),
        supports_tool_calling: agenticEntitled && model.supports_tools,
      };
      await saveAiProviderCmd(config);
      if (savedIndex >= 0) updateProvider(savedIndex, config);
      else addProvider(config);
      setActiveProvider(config.name);
      setNotice(`${model.name} is now the active AI provider.`);
    });
  };

  const networkIds = devices.filter((d) => d.link !== "usb").map((d) => d.device_id);
  const hasConflict = new Set(networkIds).size < networkIds.length;

  return (
    <div className="px-6 pt-8 pb-6 space-y-6">
      <div>
        <h1 className="text-3xl font-bold">Tiiny</h1>
        <p className="text-muted-foreground mt-1">
          Run models on a Tiiny device. Free, and your data stays on your own hardware.
        </p>
      </div>

      {error && <div className="rounded-md bg-destructive/10 text-destructive p-3 text-sm">{error}</div>}
      {notice && <div className="rounded-md bg-muted p-3 text-sm">{notice}</div>}

      <Card>
        <CardHeader>
          <CardTitle>1. Choose your device</CardTitle>
        </CardHeader>
        <CardContent className="space-y-4">
          <Button onClick={find} disabled={busy}>
            <Search className="w-4 h-4 mr-2" />
            Find Tiiny
          </Button>
          <div className="flex items-end gap-2">
            <div className="space-y-2 flex-1">
              <Label htmlFor="tiiny-address">Or enter its IP address</Label>
              <Input
                id="tiiny-address"
                value={address}
                onChange={(e) => setAddress(e.target.value)}
                placeholder="192.168.1.20"
              />
            </div>
            <Button variant="outline" onClick={check} disabled={busy || !address}>
              Check
            </Button>
          </div>
          {hasConflict && (
            <p className="text-sm text-destructive">
              One device is answering at more than one address. Choose the address you know is
              yours.
            </p>
          )}
          {devices.map((device) => (
            <div
              key={device.address}
              className="flex items-center justify-between rounded-md border p-3"
            >
              <div>
                <p className="text-sm font-medium">{device.device_name}</p>
                <p className="text-xs text-muted-foreground">
                  {device.serial_number} · {device.address} · {device.link === "usb" ? "USB" : "Network"}
                </p>
              </div>
              <Button size="sm" variant="outline" onClick={() => choose(device)} disabled={busy}>
                Use this device
              </Button>
            </div>
          ))}
        </CardContent>
      </Card>

      <Card>
        <CardHeader>
          <CardTitle>2. Connect</CardTitle>
        </CardHeader>
        <CardContent className="space-y-3">
          <p className="text-sm text-muted-foreground">
            {selected
              ? `Selected device at ${selected.address}. Get its key with "tiiny auth key".`
              : "Choose a device first."}
          </p>
          <div className="flex items-end gap-2">
            <div className="space-y-2 flex-1">
              <Label htmlFor="tiiny-key">API key</Label>
              <Input
                id="tiiny-key"
                type="password"
                value={apiKey}
                onChange={(e) => setApiKey(e.target.value)}
              />
            </div>
            <Button onClick={connect} disabled={busy || !selected || !apiKey}>
              Connect
            </Button>
          </div>
        </CardContent>
      </Card>

      {status && selected && (
        <Card>
          <CardHeader>
            <div className="flex items-center justify-between">
              <CardTitle>3. Models on {status.device.device_name}</CardTitle>
              <Button size="sm" variant="ghost" onClick={connect} disabled={busy}>
                <RefreshCw className="w-4 h-4 mr-2" />
                Refresh
              </Button>
            </div>
          </CardHeader>
          <CardContent className="space-y-3">
            <p className="text-xs text-muted-foreground">
              NPU memory used: {status.npu_used} of {status.npu_total}. Download models in TiinyOS.
            </p>
            <Progress value={status.npu_used} max={status.npu_total} />
            {status.models.length === 0 && (
              <p className="text-sm">No chat models downloaded yet.</p>
            )}
            {status.models.map((model) => (
              <div key={model.id} className="rounded-md border p-3 space-y-2">
                <div className="flex items-center justify-between gap-2">
                  <div>
                    <p className="text-sm font-medium">{model.name}</p>
                    <p className="text-xs text-muted-foreground">Needs {model.npu_usage} NPU units</p>
                  </div>
                  <div className="flex items-center gap-2">
                    <Badge variant="secondary">{model.state}</Badge>
                    {model.state === "running" && (
                      <Button size="sm" onClick={() => chatWith(model)} disabled={busy}>
                        Use for chat
                      </Button>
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
      )}
    </div>
  );
}
