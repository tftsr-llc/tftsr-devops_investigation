// Copyright (c) 2025 Shaun Arman
// MIT License - see LICENSE file for details

import React, { useState, useEffect, useRef } from "react";
import { Routes, Route } from "react-router-dom";
import {
  Home,
  Plus,
  Clock,
  Users,
  Cpu,
  Bot,
  Shield,
  Link,
  Plug,
  ChevronLeft,
  ChevronRight,
  Sun,
  Moon,
  Terminal,
  SquareTerminal,
  FileCode,
  RefreshCw,
  Server,
  Server as ServerIcon,
  Settings,
  Database,
  Wrench,
  KeyRound,
  Network,
  HardDrive,
} from "lucide-react";
import { Toaster } from "sonner";
import { SidebarNav, type NavItem } from "@/components/SidebarNav";
import { useSettingsStore } from "@/stores/settingsStore";
import { BottomPanel } from "@/components/BottomPanel";
import {
  getAppVersionCmd,
  loadAiProvidersCmd,
  testProviderConnectionCmd,
  shutdownPortForwardsCmd,
  updateSettingsCmd,
} from "@/lib/tauriCommands";

import Dashboard from "@/pages/Dashboard";
import NewIssue from "@/pages/NewIssue";
import LogUpload from "@/pages/LogUpload";
import Triage from "@/pages/Triage";
import Resolution from "@/pages/Resolution";
import RCA from "@/pages/RCA";
import Postmortem from "@/pages/Postmortem";
import History from "@/pages/History";
import RemoteDesktopPage from "@/pages/Remote/RemoteDesktopPage";
import { RemoteDesktopPage as RemoteDesktopPageAlt } from "@/pages/RemoteDesktop/RemoteDesktopPage";
import TerminalPage from "@/pages/Terminal/TerminalPage";
import AIProviders from "@/pages/Settings/AIProviders";
import Ollama from "@/pages/Settings/Ollama";
import Tiiny from "@/pages/Settings/Tiiny";
import Integrations from "@/pages/Settings/Integrations";
import MCPServers from "@/pages/Settings/MCPServers";
import Security from "@/pages/Settings/Security";
import ShellExecution from "@/pages/Settings/ShellExecution";
import EvidenceTargets from "@/pages/Settings/EvidenceTargets";
import KubeconfigManager from "@/pages/Settings/KubeconfigManager";
import { KubernetesPage } from "@/pages/Kubernetes/KubernetesPage";
import { ShellApprovalModal } from "@/components/ShellApprovalModal";
import { ProxmoxRemotesPage } from "@/pages/Proxmox/RemotesPage";
import { ProxmoxVMsPage } from "@/pages/Proxmox/VMsPage";
import { ProxmoxContainersPage } from "@/pages/Proxmox/ContainersPage";
import { ProxmoxStoragePage } from "@/pages/Proxmox/StoragePage";
import { ProxmoxNetworkPage } from "@/pages/Proxmox/NetworkPage";
import { ProxmoxFirewallPage } from "@/pages/Proxmox/FirewallPage";
import { ProxmoxACLPage } from "@/pages/Proxmox/ACLPage";
import { ProxmoxBackupPage } from "@/pages/Proxmox/BackupPage";
import { ProxmoxCephPage } from "@/pages/Proxmox/CephPage";
import { ProxmoxPBSPage } from "@/pages/Proxmox/PBSPage";
import { ProxmoxSDNPage } from "@/pages/Proxmox/SDNPage";
import { ProxmoxHAPage } from "@/pages/Proxmox/HAPage";
import { ProxmoxTasksPage } from "@/pages/Proxmox/TasksPage";
import { ProxmoxCertificatesPage } from "@/pages/Proxmox/CertificatesPage";
import { ProxmoxSubscriptionPage } from "@/pages/Proxmox/SubscriptionPage";
import { ProxmoxNotesPage } from "@/pages/Proxmox/NotesPage";
import { ProxmoxSearchPage } from "@/pages/Proxmox/SearchPage";
import { ProxmoxAdminPage } from "@/pages/Proxmox/AdminPage";
import { ProxmoxNodeDetailPage } from "@/pages/Proxmox/NodeDetailPage";
import { ProxmoxConsolePage } from "@/pages/Proxmox/ConsolePage";
import { ProxmoxShellPage } from "@/pages/Proxmox/ShellPage";
import { ProxmoxSettings } from "@/pages/Settings/Proxmox";
import { Updater } from "@/pages/Settings/Updater";
import { License } from "@/pages/Settings/License";
import { LicenseBanner } from "@/components/LicenseBanner";
import { EntitlementErrorHandler } from "@/components/EntitlementErrorHandler";
import { RequireEntitlement } from "@/components/RequireEntitlement";
import { TeamPage } from "@/pages/Team/TeamPage";
import { AuditOffloadSettings } from "@/pages/Settings/AuditOffload";
import { JumpServerSettings } from "@/pages/Settings/JumpServerSettings";
import { ENTITLEMENTS } from "@/lib/entitlements";
import { RouteErrorBoundary } from "@/components/RouteErrorBoundary";

// Database Management Pages
import { ConnectionManager } from "@/pages/Database/ConnectionManager";
import { SQLEditor } from "@/pages/Database/SQLEditor";
import { SchemaExplorer } from "@/pages/Database/SchemaExplorer";
import { TableBrowserPage } from "@/pages/Database/TableBrowserPage";
import { QueryHistoryPage } from "@/pages/Database/QueryHistory";
import { ImportExport } from "@/pages/Database/ImportExport";
import { ERDiagram } from "@/pages/Database/ERDiagram";
import { QueryBuilder } from "@/pages/Database/QueryBuilder";

const navItems: NavItem[] = [
  { id: "dashboard", to: "/", icon: Home, label: "Dashboard" },
  { id: "new-issue", to: "/new-issue", icon: Plus, label: "New Issue" },
  {
    id: "tools",
    icon: Wrench,
    label: "Tools",
    children: [
      { id: "kubernetes", to: "/kubernetes", icon: Server, label: "Kubernetes", entitlement: ENTITLEMENTS.KUBERNETES },
      {
        id: "proxmox",
        to: "/proxmox",
        entitlement: ENTITLEMENTS.PROXMOX,
        icon: ServerIcon,
        label: "Proxmox",
        children: [
          { id: "proxmox-search", to: "/proxmox/search", label: "Search" },
          { id: "proxmox-remotes", to: "/proxmox/remotes", label: "Remotes" },
          { id: "proxmox-vms", to: "/proxmox/vms", label: "VMs" },
          { id: "proxmox-containers", to: "/proxmox/containers", label: "Containers" },
          { id: "proxmox-storage", to: "/proxmox/storage", label: "Storage" },
          { id: "proxmox-network", to: "/proxmox/network", label: "Network" },
          { id: "proxmox-firewall", to: "/proxmox/firewall", label: "Firewall" },
          { id: "proxmox-ceph", to: "/proxmox/ceph", label: "Ceph" },
          { id: "proxmox-sdn", to: "/proxmox/sdn", label: "SDN" },
          { id: "proxmox-ha", to: "/proxmox/ha", label: "HA Groups" },
          { id: "proxmox-backup", to: "/proxmox/backup", label: "Backup" },
          { id: "proxmox-pbs", to: "/proxmox/pbs", label: "PBS" },
          { id: "proxmox-tasks", to: "/proxmox/tasks", label: "Tasks" },
          { id: "proxmox-notes", to: "/proxmox/notes", label: "Notes" },
          { id: "proxmox-certificates", to: "/proxmox/certificates", label: "Certificates" },
          { id: "proxmox-subscriptions", to: "/proxmox/subscriptions", label: "Subscriptions" },
          { id: "proxmox-admin", to: "/proxmox/admin", label: "Administration" },
          { id: "proxmox-nodes", to: "/proxmox/nodes", label: "Node Detail" },
        ],
      },
      {
        id: "database",
        entitlement: ENTITLEMENTS.DB_GUI,
        icon: Database,
        label: "Database",
        children: [
          { id: "db-connections", to: "/database/connections", label: "Connections" },
          { id: "db-editor", to: "/database/editor", label: "SQL Editor" },
          { id: "db-query-builder", to: "/database/query-builder", label: "Query Builder" },
          { id: "db-schema", to: "/database/schema", label: "Schema Explorer" },
          { id: "db-browser", to: "/database/browser", label: "Table Browser" },
          { id: "db-history", to: "/database/history", label: "Query History" },
          { id: "db-import-export", to: "/database/import-export", label: "Import/Export" },
          { id: "db-er-diagram", to: "/database/er-diagram", label: "ER Diagram" },
        ],
      },
      { id: "remote-desktop", to: "/remote-desktop", icon: Server, label: "Remote Desktop", entitlement: ENTITLEMENTS.REMOTE_DESKTOP },
      // No `entitlement`: a generic OS shell is unlicensed by design, matching
      // the Rust guard which permits SessionType::LocalTerminal without the
      // KUBERNETES entitlement. See pages/Terminal/TerminalPage.
      { id: "terminal", to: "/terminal", icon: SquareTerminal, label: "Terminal" },
    ],
  },
  { id: "history", to: "/history", icon: Clock, label: "History" },
  { id: "team", to: "/team", icon: Users, label: "Team", entitlement: ENTITLEMENTS.TEAM_AUDIT },
];

const settingsNavItem: NavItem = {
  id: "settings",
  icon: Settings,
  label: "Settings",
  children: [
    { id: "settings-providers", to: "/settings/providers", icon: Cpu, label: "AI Providers" },
    { id: "settings-ollama", to: "/settings/ollama", icon: Bot, label: "Ollama" },
    { id: "settings-tiiny", to: "/settings/tiiny", icon: HardDrive, label: "Tiiny" },
    { id: "settings-shell", to: "/settings/shell", icon: Terminal, label: "Shell Execution", entitlement: ENTITLEMENTS.KUBERNETES },
    { id: "settings-kubeconfig", to: "/settings/kubeconfig", icon: FileCode, label: "Kubeconfig", entitlement: ENTITLEMENTS.KUBERNETES },
    { id: "settings-integrations", to: "/settings/integrations", icon: Link, label: "Integrations", entitlement: ENTITLEMENTS.INTEGRATIONS },
    { id: "settings-mcp", to: "/settings/mcp", icon: Plug, label: "MCP Servers", entitlement: ENTITLEMENTS.AGENTIC },
    { id: "settings-evidence", to: "/settings/evidence", icon: HardDrive, label: "Evidence Targets", entitlement: ENTITLEMENTS.AGENTIC },
    { id: "settings-security", to: "/settings/security", icon: Shield, label: "Security" },
    { id: "settings-offload", to: "/settings/audit-offload", icon: Database, label: "Audit Offload", entitlement: ENTITLEMENTS.AUDIT_OFFLOAD },
    { id: "settings-jump-server", to: "/settings/jump-server", icon: Network, label: "Global Jump Server" },
    { id: "settings-updater", to: "/settings/updater", icon: RefreshCw, label: "Updater" },
    { id: "settings-license", to: "/settings/license", icon: KeyRound, label: "License" },
    { id: "settings-proxmox", to: "/settings/proxmox", icon: Settings, label: "Proxmox" },
  ],
};

export default function App() {
  const [collapsed, setCollapsed] = useState(false);
  const [expandedSections, setExpandedSections] = useState<string[]>([]);
  const [appVersion, setAppVersion] = useState("");
  const {
    theme,
    setTheme,
    setProviders,
    getActiveProvider,
    pii_enabled_patterns,
  } = useSettingsStore();
  const cleanupDone = useRef(false);

  useEffect(() => {
    getAppVersionCmd().then(setAppVersion).catch(() => {});
  }, []);

  // Push the persisted PII-pattern settings into the backend on launch.
  // AppState.settings starts fresh from AppSettings::default() on every
  // process start (it isn't loaded from anywhere), so without this a
  // restarted app silently resets PII filtering to "all enabled" regardless
  // of what the user previously configured in Security settings.
  useEffect(() => {
    updateSettingsCmd({ pii_enabled_patterns }).catch((err) => {
      console.error("Failed to sync PII settings to backend:", err);
    });
    // Intentionally run once on mount — this is a one-time boot sync, not a
    // live subscription to store changes (Security.tsx pushes those itself).
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  // Cleanup port forwards on app unmount
  useEffect(() => {
    return () => {
      if (!cleanupDone.current) {
        cleanupDone.current = true;
        void shutdownPortForwardsCmd().catch((err) => {
          console.error("Failed to shutdown port forwards:", err);
        });
      }
    };
  }, []);

  // Apply dark mode class to html element for proper CSS cascade
  useEffect(() => {
    if (theme === "dark") {
      document.documentElement.classList.add("dark");
    } else {
      document.documentElement.classList.remove("dark");
    }
  }, [theme]);

  // Load providers and auto-test active provider on startup
  useEffect(() => {
    const initializeProviders = async () => {
      try {
        const providers = await loadAiProvidersCmd();
        setProviders(providers);

        // Auto-test the active provider
        const activeProvider = getActiveProvider();
        if (activeProvider) {
          try {
            await testProviderConnectionCmd(activeProvider);
          } catch (err) {
            console.warn("⚠ Active provider connection test failed:", activeProvider.name, err);
          }
        }
      } catch (err) {
        console.error("Failed to initialize AI providers:", err);
      }
    };
    initializeProviders();
  }, [setProviders, getActiveProvider]);

  return (
    <>
      <ShellApprovalModal />
      {/* The app shell owns the viewport height and stacks the routed content
          grid above the bottom dock panel.

          This wrapper is the fix for the reported "clicking Terminal does
          nothing" bug. Previously the grid itself carried `h-screen` and
          `<BottomPanel />` was rendered as a sibling *after* it, so the panel
          was laid out starting at exactly y == viewport height — entirely
          below the fold — while `html`/`body` kept their default
          `overflow: visible` and no element in the chrome offered a scrollbar.
          Measured in a real browser on the broken build: viewport 437px, panel
          rect top=437 bottom=757 height=320, display:flex, visibility:visible,
          containing a fully rendered 284px terminal that was unreachable.
          Both children now share one h-screen flex column, so the grid shrinks
          to make room for the panel instead of pushing it off-screen. */}
      <div data-testid="app-shell" className="flex h-screen flex-col overflow-hidden">
      <div data-testid="app-shell-grid" className="grid min-h-0 flex-1" style={{ gridTemplateColumns: collapsed ? "64px 1fr" : "240px 1fr" }}>
        {/* Sidebar */}
        <aside className="bg-card border-r flex flex-col h-full overflow-y-auto">
          {/* Logo */}
          <div className="flex items-center justify-between px-4 py-4 border-b">
            {!collapsed && (
              <span className="text-lg font-bold text-foreground tracking-tight">
                Troubleshooting and RCA Assistant
              </span>
            )}
            <button
              onClick={() => setCollapsed((c) => !c)}
              className="p-1 rounded hover:bg-accent text-muted-foreground"
            >
              {collapsed ? <ChevronRight className="w-4 h-4" /> : <ChevronLeft className="w-4 h-4" />}
            </button>
          </div>

          {/* Main nav */}
          <nav className="flex-1 px-2 py-3 space-y-1">
            <SidebarNav
              items={navItems}
              collapsed={collapsed}
              expandedSections={expandedSections}
              onToggleSection={(id) =>
                setExpandedSections((prev) =>
                  prev.includes(id) ? prev.filter((t) => t !== id) : [...prev, id]
                )
              }
            />

            {/* Settings section */}
            <div className="pt-4">
              <SidebarNav
                items={[settingsNavItem]}
                collapsed={collapsed}
                expandedSections={expandedSections}
                onToggleSection={(id) =>
                  setExpandedSections((prev) =>
                    prev.includes(id) ? prev.filter((t) => t !== id) : [...prev, id]
                  )
                }
              />
            </div>
          </nav>

          {/* Version + Theme toggle */}
          <div className="px-4 py-3 border-t flex items-center justify-between">
            <span className="text-xs text-muted-foreground">
              {appVersion ? `v${appVersion}` : ""}
            </span>
            <button
              onClick={() => setTheme(theme === "dark" ? "light" : "dark")}
              className="p-1 rounded hover:bg-accent text-muted-foreground"
              title={theme === "dark" ? "Switch to light mode" : "Switch to dark mode"}
            >
              {theme === "dark" ? <Sun className="w-4 h-4" /> : <Moon className="w-4 h-4" />}
            </button>
          </div>
        </aside>

        {/* Main content */}
        <main className="min-h-0 overflow-y-auto bg-background">
          <EntitlementErrorHandler />
          <LicenseBanner />
          <RouteErrorBoundary>
          <Routes>
            <Route path="/" element={<Dashboard />} />
            <Route path="/new-issue" element={<NewIssue />} />
            <Route path="/issue/:id/logs" element={<LogUpload />} />
            <Route path="/issue/:id/triage" element={<Triage />} />
            <Route path="/issue/:id/resolution" element={<Resolution />} />
            <Route path="/issue/:id/rca" element={<RCA />} />
            <Route path="/issue/:id/postmortem" element={<Postmortem />} />
            <Route path="/history" element={<History />} />
            <Route path="/remote" element={<RequireEntitlement code={ENTITLEMENTS.REMOTE_DESKTOP}><RemoteDesktopPageAlt /></RequireEntitlement>} />
            <Route path="/team" element={<RequireEntitlement code={ENTITLEMENTS.TEAM_AUDIT}><TeamPage /></RequireEntitlement>} />
            <Route path="/settings/audit-offload" element={<RequireEntitlement code={ENTITLEMENTS.AUDIT_OFFLOAD}><AuditOffloadSettings /></RequireEntitlement>} />
            <Route path="/settings/jump-server" element={<JumpServerSettings />} />
            <Route path="/settings/evidence" element={<RequireEntitlement code={ENTITLEMENTS.AGENTIC}><EvidenceTargets /></RequireEntitlement>} />
            <Route path="/settings/providers" element={<AIProviders />} />
            <Route path="/settings/ollama" element={<Ollama />} />
            <Route path="/settings/tiiny" element={<Tiiny />} />
            <Route path="/settings/shell" element={<RequireEntitlement code={ENTITLEMENTS.KUBERNETES}><ShellExecution /></RequireEntitlement>} />
            <Route path="/settings/kubeconfig" element={<RequireEntitlement code={ENTITLEMENTS.KUBERNETES}><KubeconfigManager /></RequireEntitlement>} />
            <Route path="/kubernetes" element={<RequireEntitlement code={ENTITLEMENTS.KUBERNETES}><KubernetesPage /></RequireEntitlement>} />
          <Route path="/proxmox/remotes" element={<RequireEntitlement code={ENTITLEMENTS.PROXMOX}><ProxmoxRemotesPage /></RequireEntitlement>} />
          <Route path="/proxmox/vms" element={<RequireEntitlement code={ENTITLEMENTS.PROXMOX}><ProxmoxVMsPage /></RequireEntitlement>} />
          <Route path="/proxmox/containers" element={<RequireEntitlement code={ENTITLEMENTS.PROXMOX}><ProxmoxContainersPage /></RequireEntitlement>} />
          <Route path="/proxmox/storage" element={<RequireEntitlement code={ENTITLEMENTS.PROXMOX}><ProxmoxStoragePage /></RequireEntitlement>} />
          <Route path="/proxmox/network" element={<RequireEntitlement code={ENTITLEMENTS.PROXMOX}><ProxmoxNetworkPage /></RequireEntitlement>} />
          <Route path="/proxmox/firewall" element={<RequireEntitlement code={ENTITLEMENTS.PROXMOX}><ProxmoxFirewallPage /></RequireEntitlement>} />
          <Route path="/remote-desktop" element={<RequireEntitlement code={ENTITLEMENTS.REMOTE_DESKTOP}><RemoteDesktopPage /></RequireEntitlement>} />
            {/* Intentionally ungated — see TerminalPage's doc comment: the Rust
                guard permits SessionType::LocalTerminal without an entitlement,
                so wrapping this route would contradict the backend. */}
            <Route path="/terminal" element={<TerminalPage />} />
          <Route path="/proxmox/acl" element={<RequireEntitlement code={ENTITLEMENTS.PROXMOX}><ProxmoxACLPage /></RequireEntitlement>} />
          <Route path="/proxmox/backup" element={<RequireEntitlement code={ENTITLEMENTS.PROXMOX}><ProxmoxBackupPage /></RequireEntitlement>} />
          <Route path="/proxmox/ceph" element={<RequireEntitlement code={ENTITLEMENTS.PROXMOX}><ProxmoxCephPage /></RequireEntitlement>} />
          <Route path="/proxmox/pbs" element={<RequireEntitlement code={ENTITLEMENTS.PROXMOX}><ProxmoxPBSPage /></RequireEntitlement>} />
          <Route path="/proxmox/sdn" element={<RequireEntitlement code={ENTITLEMENTS.PROXMOX}><ProxmoxSDNPage /></RequireEntitlement>} />
          <Route path="/proxmox/ha" element={<RequireEntitlement code={ENTITLEMENTS.PROXMOX}><ProxmoxHAPage /></RequireEntitlement>} />
          <Route path="/proxmox/tasks" element={<RequireEntitlement code={ENTITLEMENTS.PROXMOX}><ProxmoxTasksPage /></RequireEntitlement>} />
          <Route path="/proxmox/certificates" element={<RequireEntitlement code={ENTITLEMENTS.PROXMOX}><ProxmoxCertificatesPage /></RequireEntitlement>} />
          <Route path="/proxmox/subscriptions" element={<RequireEntitlement code={ENTITLEMENTS.PROXMOX}><ProxmoxSubscriptionPage /></RequireEntitlement>} />
          <Route path="/proxmox/notes" element={<RequireEntitlement code={ENTITLEMENTS.PROXMOX}><ProxmoxNotesPage /></RequireEntitlement>} />
          <Route path="/proxmox/search" element={<RequireEntitlement code={ENTITLEMENTS.PROXMOX}><ProxmoxSearchPage /></RequireEntitlement>} />
          <Route path="/proxmox/admin" element={<RequireEntitlement code={ENTITLEMENTS.PROXMOX}><ProxmoxAdminPage /></RequireEntitlement>} />
          <Route path="/proxmox/nodes" element={<RequireEntitlement code={ENTITLEMENTS.PROXMOX}><ProxmoxNodeDetailPage /></RequireEntitlement>} />
          <Route path="/proxmox/console/:clusterId/:node/:vmid/:kind" element={<RequireEntitlement code={ENTITLEMENTS.PROXMOX}><ProxmoxConsolePage /></RequireEntitlement>} />
          <Route path="/proxmox/shell/:clusterId/:node" element={<RequireEntitlement code={ENTITLEMENTS.PROXMOX}><ProxmoxShellPage /></RequireEntitlement>} />
          <Route path="/settings/updater" element={<Updater />} />
          <Route path="/settings/license" element={<License />} />
          <Route path="/settings/proxmox" element={<ProxmoxSettings />} />
            <Route path="/settings/integrations" element={<RequireEntitlement code={ENTITLEMENTS.INTEGRATIONS}><Integrations /></RequireEntitlement>} />
            <Route path="/settings/mcp" element={<RequireEntitlement code={ENTITLEMENTS.AGENTIC}><MCPServers /></RequireEntitlement>} />
            <Route path="/settings/security" element={<Security />} />

            {/* Database Management Routes */}
            <Route path="/database/connections" element={<RequireEntitlement code={ENTITLEMENTS.DB_GUI}><ConnectionManager /></RequireEntitlement>} />
            <Route path="/database/editor" element={<RequireEntitlement code={ENTITLEMENTS.DB_GUI}><SQLEditor /></RequireEntitlement>} />
            <Route path="/database/query-builder" element={<RequireEntitlement code={ENTITLEMENTS.DB_GUI}><QueryBuilder /></RequireEntitlement>} />
            <Route path="/database/schema" element={<RequireEntitlement code={ENTITLEMENTS.DB_GUI}><SchemaExplorer /></RequireEntitlement>} />
            <Route path="/database/browser" element={<RequireEntitlement code={ENTITLEMENTS.DB_GUI}><TableBrowserPage /></RequireEntitlement>} />
            <Route path="/database/history" element={<RequireEntitlement code={ENTITLEMENTS.DB_GUI}><QueryHistoryPage /></RequireEntitlement>} />
            <Route path="/database/import-export" element={<RequireEntitlement code={ENTITLEMENTS.DB_GUI}><ImportExport /></RequireEntitlement>} />
            <Route path="/database/er-diagram" element={<RequireEntitlement code={ENTITLEMENTS.DB_GUI}><ERDiagram /></RequireEntitlement>} />
          </Routes>
          </RouteErrorBoundary>
        </main>
      </div>
      {/* Inside the shell (see the app-shell comment above) so it occupies real
          on-screen space instead of being laid out past the bottom edge. */}
      <BottomPanel />
      </div>
      <Toaster richColors position="top-right" />
    </>
  );
}
