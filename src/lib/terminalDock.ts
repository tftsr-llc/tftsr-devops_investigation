import { useBottomPanelStore, BottomPanelTabType } from "@/stores/bottomPanelStore";

/**
 * Open a new shell in the bottom dock. `kubeconfigId` (the same id as the
 * connected cluster) makes the backend export that kubeconfig; without it the
 * shell uses the active one.
 */
export function openTerminalTab(kubeconfigId?: string | null): void {
  useBottomPanelStore.getState().openTab({
    type: BottomPanelTabType.TERMINAL,
    key: crypto.randomUUID(),
    title: "Terminal",
    data: kubeconfigId ? { kubeconfigId } : {},
  });
}
