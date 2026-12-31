import { useEffect, useState } from "react";
import { listen } from "@tauri-apps/api/event";

interface Progress {
  issue_id: string;
  done: number;
  total: number;
}

/** Shown while a large attachment is being read part by part. */
export function AttachmentProgress({ issueId, active }: { issueId: string; active: boolean }) {
  const [progress, setProgress] = useState<Progress | null>(null);

  useEffect(() => {
    let cancelled = false;
    let stop: (() => void) | undefined;
    listen<Progress>("chat:attachment-progress", (event) => {
      if (event.payload.issue_id === issueId) setProgress(event.payload);
    }).then((unlisten) => {
      if (cancelled) unlisten();
      else stop = unlisten;
    });
    return () => {
      cancelled = true;
      stop?.();
    };
  }, [issueId]);

  useEffect(() => {
    if (!active) setProgress(null);
  }, [active]);

  if (!active || !progress) return null;
  return (
    <p role="status" className="px-4 py-1 text-sm text-muted-foreground">
      Reading attachments: part {progress.done} of {progress.total}
    </p>
  );
}
