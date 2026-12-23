import { useEffect } from "react";
import { listen } from "@tauri-apps/api/event";

/** Run `onChange` whenever the backend imports, updates or removes kubeconfigs. */
export function useKubeconfigsChanged(onChange: () => void): void {
  useEffect(() => {
    const unlisten = listen("kubeconfigs-changed", () => onChange());
    return () => {
      unlisten.then((stop) => stop()).catch(console.error);
    };
  }, [onChange]);
}
