// Copyright (c) 2025 Shaun Arman
// MIT License - see LICENSE file for details

import { useEffect, useState } from "react";
import { Card, CardContent, CardHeader, CardTitle } from "@/components/ui/index";
import { Button } from "@/components/ui/index";
import { Badge } from "@/components/ui/index";
import { Input } from "@/components/ui/index";
import { Textarea } from "@/components/ui/index";
import { AlertCircle, CheckCircle2, Clock, Lock, ShieldOff } from "lucide-react";
import { useLicenseStore } from "@/stores/licenseStore";

function StatusBadge() {
  const licenseState = useLicenseStore((s) => s.licenseState);

  if (!licenseState) return null;

  switch (licenseState.type) {
    case "ValidOnline":
    case "ValidOffline":
      return (
        <Badge variant="success" className="gap-1">
          <CheckCircle2 className="h-3 w-3" />
          Active
        </Badge>
      );
    case "Grace":
      return (
        <Badge variant="secondary" className="gap-1">
          <Clock className="h-3 w-3" />
          Grace period
        </Badge>
      );
    case "Locked":
      return (
        <Badge variant="destructive" className="gap-1">
          <Lock className="h-3 w-3" />
          Locked
        </Badge>
      );
    case "Unlicensed":
      return (
        <Badge variant="outline" className="gap-1">
          <ShieldOff className="h-3 w-3" />
          Unlicensed
        </Badge>
      );
  }
}

function StatusDetails() {
  const licenseState = useLicenseStore((s) => s.licenseState);
  if (!licenseState) return null;

  switch (licenseState.type) {
    case "ValidOnline":
      return (
        <div className="text-sm text-muted-foreground space-y-1">
          <div>
            Machines: {licenseState.machines_used}
            {licenseState.machines_max != null ? ` / ${licenseState.machines_max}` : ""}
          </div>
          {licenseState.entitlements.length > 0 && (
            <div>Entitlements: {licenseState.entitlements.join(", ")}</div>
          )}
        </div>
      );
    case "ValidOffline":
      return (
        <div className="text-sm text-muted-foreground space-y-1">
          <div>Expiry: {licenseState.expiry ?? "perpetual"}</div>
          {licenseState.entitlements.length > 0 && (
            <div>Entitlements: {licenseState.entitlements.join(", ")}</div>
          )}
        </div>
      );
    case "Grace":
      return (
        <div className="text-sm text-muted-foreground">
          Can't reach the licensing server. Full access continues until {licenseState.expires_at}.
        </div>
      );
    case "Locked":
      return <div className="text-sm text-destructive">{licenseState.reason}</div>;
    case "Unlicensed":
      return (
        <div className="text-sm text-muted-foreground">
          No license activated. MIT core features remain fully available.
        </div>
      );
  }
}

export function License() {
  const { licenseState, isLoading, error, refresh, activate, importOffline, deactivate } =
    useLicenseStore();
  const [key, setKey] = useState("");
  const [certText, setCertText] = useState("");
  const [activateError, setActivateError] = useState<string | null>(null);
  const [importError, setImportError] = useState<string | null>(null);

  useEffect(() => {
    void refresh();
  }, [refresh]);

  const handleActivate = async () => {
    setActivateError(null);
    try {
      await activate(key.trim());
      setKey("");
    } catch (err) {
      setActivateError(String(err));
    }
  };

  const handleImport = async () => {
    setImportError(null);
    try {
      await importOffline(certText.trim());
      setCertText("");
    } catch (err) {
      setImportError(String(err));
    }
  };

  const isLicensed =
    licenseState?.type === "ValidOnline" ||
    licenseState?.type === "ValidOffline" ||
    licenseState?.type === "Grace";

  return (
    <div className="space-y-4">
      <div>
        <h1 className="text-2xl font-bold">License</h1>
        <p className="text-muted-foreground">Manage your TRCAA license</p>
      </div>

      <Card>
        <CardHeader className="flex flex-row items-center justify-between space-y-0 pb-2">
          <CardTitle>Status</CardTitle>
          <StatusBadge />
        </CardHeader>
        <CardContent className="space-y-3">
          {error && (
            <div className="flex items-center space-x-2 rounded-lg bg-destructive/15 p-3 text-destructive">
              <AlertCircle className="h-4 w-4 flex-shrink-0" />
              <span className="text-sm">{error}</span>
            </div>
          )}
          <StatusDetails />
          {isLicensed && (
            <Button variant="outline" size="sm" onClick={() => void deactivate()} disabled={isLoading}>
              Deactivate license
            </Button>
          )}
        </CardContent>
      </Card>

      <Card>
        <CardHeader>
          <CardTitle>Activate a license key</CardTitle>
        </CardHeader>
        <CardContent className="space-y-3">
          {activateError && (
            <div className="flex items-center space-x-2 rounded-lg bg-destructive/15 p-3 text-destructive">
              <AlertCircle className="h-4 w-4 flex-shrink-0" />
              <span className="text-sm">{activateError}</span>
            </div>
          )}
          <div className="flex gap-2">
            <Input
              placeholder="Paste your license key"
              value={key}
              onChange={(e) => setKey(e.target.value)}
            />
            <Button onClick={() => void handleActivate()} disabled={isLoading || key.trim() === ""}>
              Activate
            </Button>
          </div>
          <p className="text-xs text-muted-foreground">
            Requires network access to the licensing server. This machine will be registered
            against your license.
          </p>
        </CardContent>
      </Card>

      <Card>
        <CardHeader>
          <CardTitle>Import an offline license file</CardTitle>
        </CardHeader>
        <CardContent className="space-y-3">
          {importError && (
            <div className="flex items-center space-x-2 rounded-lg bg-destructive/15 p-3 text-destructive">
              <AlertCircle className="h-4 w-4 flex-shrink-0" />
              <span className="text-sm">{importError}</span>
            </div>
          )}
          <Textarea
            placeholder={"-----BEGIN LICENSE FILE-----\n...\n-----END LICENSE FILE-----"}
            className="font-mono text-xs min-h-[140px]"
            value={certText}
            onChange={(e) => setCertText(e.target.value)}
          />
          <Button
            onClick={() => void handleImport()}
            disabled={isLoading || certText.trim() === ""}
          >
            Import
          </Button>
          <p className="text-xs text-muted-foreground">
            For air-gapped machines. Verified entirely locally -- no network access needed. Download
            the file from the customer portal on a machine with network access first.
          </p>
        </CardContent>
      </Card>
    </div>
  );
}
