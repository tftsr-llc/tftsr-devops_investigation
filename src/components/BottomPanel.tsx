import React, { useCallback, useEffect, useRef } from "react";
import { ChevronDown, Plus } from "lucide-react";
import {
  useBottomPanelStore,
  BottomPanelTabType,
  MIN_PANEL_HEIGHT,
  MAX_PANEL_HEIGHT,
  type BottomPanelTab,
} from "@/stores/bottomPanelStore";
import { useKubernetesStore } from "@/stores/kubernetesStore";
import { openTerminalTab } from "@/lib/terminalDock";
import { BottomPanelManager } from "./BottomPanelManager";
import { LogsTab, type LogsTabData } from "./dock/LogsTab";
import { TerminalTab, type TerminalTabData } from "./dock/TerminalTab";
import { LocalTerminalTab, type LocalTerminalTabData } from "./dock/LocalTerminalTab";
import { YamlEditorTab, type YamlEditorTabData } from "./dock/YamlEditorTab";
import { cn } from "@/lib/utils";

/**
 * Bottom dock panel — DevTools-style. Houses tabs for pod logs, terminals, YAML
 * editing, resource creation, and Helm install/upgrade flows.
 *
 * Renders only when the store reports the panel as open and at least one tab
 * exists. Visibility, active tab, and tab list all live in the store; this
 * component owns drag-resize, keyboard shortcuts, and content dispatch.
 */
export function BottomPanel() {
  const isOpen = useBottomPanelStore((s) => s.isOpen);
  const height = useBottomPanelStore((s) => s.height);
  const tabs = useBottomPanelStore((s) => s.tabs);
  const activeTabId = useBottomPanelStore((s) => s.activeTabId);
  const setHeight = useBottomPanelStore((s) => s.setHeight);
  const closePanel = useBottomPanelStore((s) => s.closePanel);
  const closeActiveTab = useBottomPanelStore((s) => s.closeActiveTab);
  const closeTab = useBottomPanelStore((s) => s.closeTab);
  const nextTab = useBottomPanelStore((s) => s.nextTab);
  const previousTab = useBottomPanelStore((s) => s.previousTab);
  const selectedClusterId = useKubernetesStore((s) => s.selectedClusterId);

  // A new shell follows the cluster the user is looking at: that of the active
  // tab (e.g. its logs) if it has one, otherwise the connected cluster.
  const handleNewTerminal = useCallback(() => {
    const data = tabs.find((t) => t.id === activeTabId)?.data;
    openTerminalTab(data?.clusterId ?? data?.kubeconfigId ?? selectedClusterId);
  }, [tabs, activeTabId, selectedClusterId]);

  const dragStateRef = useRef<{ startY: number; startHeight: number } | null>(null);

  // ── Drag-to-resize ────────────────────────────────────────────────────────
  const handleDragMouseDown = useCallback(
    (e: React.MouseEvent) => {
      e.preventDefault();
      dragStateRef.current = { startY: e.clientY, startHeight: height };

      const onMove = (ev: MouseEvent) => {
        if (!dragStateRef.current) return;
        const delta = dragStateRef.current.startY - ev.clientY;
        const next = dragStateRef.current.startHeight + delta;
        setHeight(next);
      };
      const onUp = () => {
        dragStateRef.current = null;
        window.removeEventListener("mousemove", onMove);
        window.removeEventListener("mouseup", onUp);
      };
      window.addEventListener("mousemove", onMove);
      window.addEventListener("mouseup", onUp);
    },
    [height, setHeight]
  );

  // ── Keyboard shortcuts ────────────────────────────────────────────────────
  useEffect(() => {
    if (!isOpen) return;

    const onKey = (e: KeyboardEvent) => {
      // Ctrl+W — close active tab. Skipped for terminal tabs: Ctrl+W is
      // delete-word-backwards in readline/bash and must reach the shell,
      // not destroy the tab out from under the user's typing.
      if (e.ctrlKey && !e.shiftKey && !e.altKey && e.key.toLowerCase() === "w") {
        const activeTab = tabs.find((t) => t.id === activeTabId);
        if (activeTab && isTerminal(activeTab)) {
          return;
        }
        e.preventDefault();
        closeActiveTab();
        return;
      }
      // Shift+Escape — hide the panel
      if (e.shiftKey && e.key === "Escape") {
        e.preventDefault();
        closePanel();
        return;
      }
      // Ctrl+. — next tab
      if (e.ctrlKey && !e.shiftKey && e.key === ".") {
        e.preventDefault();
        nextTab();
        return;
      }
      // Ctrl+, — previous tab
      if (e.ctrlKey && !e.shiftKey && e.key === ",") {
        e.preventDefault();
        previousTab();
        return;
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [isOpen, closeActiveTab, closePanel, nextTab, previousTab, tabs, activeTabId]);

  if (!isOpen || tabs.length === 0) return null;

  const activeTab = tabs.find((t) => t.id === activeTabId) ?? tabs[0]!;
  const clampedHeight = Math.min(MAX_PANEL_HEIGHT, Math.max(MIN_PANEL_HEIGHT, height));

  return (
    <div
      data-testid="bottom-panel"
      className={cn(
        "flex flex-col border-t border-border bg-background shrink-0",
        "shadow-[0_-2px_8px_rgba(0,0,0,0.04)]"
      )}
      style={{ height: `${clampedHeight}px` }}
    >
      {/* Drag handle */}
      <div
        data-testid="bottom-panel-drag-handle"
        role="separator"
        aria-orientation="horizontal"
        aria-label="Resize bottom panel"
        onMouseDown={handleDragMouseDown}
        className="h-1 w-full cursor-row-resize bg-border hover:bg-primary/50 transition-colors flex-shrink-0"
      />

      {/* Tab strip */}
      <div className="flex items-stretch border-b border-border bg-card flex-shrink-0">
        <BottomPanelManager />
        <button
          type="button"
          aria-label="New terminal"
          title="New terminal"
          onClick={handleNewTerminal}
          className="px-2 text-muted-foreground hover:text-foreground hover:bg-accent transition-colors"
        >
          <Plus className="w-4 h-4" />
        </button>
        <button
          type="button"
          aria-label="Hide bottom panel"
          onClick={closePanel}
          className="ml-auto px-2 text-muted-foreground hover:text-foreground hover:bg-accent transition-colors"
        >
          <ChevronDown className="w-4 h-4" />
        </button>
      </div>

      {/* Tab content. Terminals stay mounted while another tab is shown,
          because unmounting one ends its shell session. They are hidden with
          `invisible` (not `display:none`) so xterm keeps its dimensions. */}
      <div className="relative flex-1 overflow-hidden min-h-0 bg-background">
        {tabs
          .filter((t) => t.id === activeTab.id || isTerminal(t))
          .map((t) => (
            <div
              key={t.id}
              className="absolute inset-0"
              style={t.id !== activeTab.id ? { visibility: "hidden" } : undefined}
            >
              <TabContent tab={t} onClose={closeTab} />
            </div>
          ))}
      </div>
    </div>
  );
}

function isTerminal(tab: BottomPanelTab): boolean {
  return (
    tab.type === BottomPanelTabType.TERMINAL || tab.type === BottomPanelTabType.LOCAL_TERMINAL
  );
}

// ─── Tab dispatcher ───────────────────────────────────────────────────────────

interface TabContentProps {
  tab: BottomPanelTab;
  onClose: (id: string) => void;
}

function TabContent({ tab, onClose }: TabContentProps) {
  switch (tab.type) {
    case BottomPanelTabType.POD_LOGS:
      return <LogsTab data={(tab.data ?? {}) as LogsTabData} />;

    case BottomPanelTabType.TERMINAL:
      return <TerminalTab data={(tab.data ?? {}) as TerminalTabData} />;

    case BottomPanelTabType.LOCAL_TERMINAL:
      return <LocalTerminalTab data={(tab.data ?? {}) as LocalTerminalTabData} />;

    case BottomPanelTabType.EDIT_RESOURCE:
    case BottomPanelTabType.CREATE_RESOURCE:
    case BottomPanelTabType.INSTALL_CHART:
    case BottomPanelTabType.UPGRADE_CHART:
      return (
        <YamlEditorTab
          tabId={tab.id}
          data={
            { ...(tab.data ?? {}), mode: tab.type } as YamlEditorTabData
          }
          onClose={onClose}
        />
      );

    default:
      return (
        <div className="p-4 text-xs text-muted-foreground">
          Unsupported tab type.
        </div>
      );
  }
}
