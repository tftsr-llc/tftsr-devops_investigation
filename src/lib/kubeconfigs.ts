import type { KubeconfigInfo } from "@/lib/tauriCommands";

/**
 * Whether an entry may be connected to without the user choosing it again.
 * Imported entries are deactivated when their file changes where it points or
 * what it runs, so only the active one qualifies.
 */
export function isConnectable(config: KubeconfigInfo): boolean {
  return !config.source_path || config.is_active;
}
