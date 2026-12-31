import { getCurrentWebview } from "@tauri-apps/api/webview";

/**
 * Calls `handler` with the paths of files dropped on the window. Tauri takes
 * drops before the page sees them, so HTML drop events never fire on desktop.
 */
export const onFileDrop = async (handler: (paths: string[]) => void) =>
  getCurrentWebview().onDragDropEvent((event) => {
    if (event.payload.type === "drop") handler(event.payload.paths);
  });
