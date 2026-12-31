import type { PiiSpan } from "@/lib/tauriCommands";
import { Badge } from "@/components/ui";

interface PiiSpanListProps {
  spans: PiiSpan[];
  /** Ids of the spans that will be redacted. */
  approved: string[];
  onToggle: (span: PiiSpan, approved: boolean) => void;
  disabled?: boolean;
}

/** What was found in one file, each with its own redact-or-keep switch. */
export function PiiSpanList({ spans, approved, onToggle, disabled }: PiiSpanListProps) {
  if (spans.length === 0) {
    return <p className="text-sm text-muted-foreground">No PII found.</p>;
  }
  return (
    <div className="space-y-2 max-h-48 overflow-y-auto">
      {spans.map((span) => {
        const redact = approved.includes(span.id);
        return (
          <div key={span.id} className="flex items-center justify-between rounded-md border p-2">
            <div className="flex items-center gap-2">
              <Badge variant={piiTypeBadgeVariant(span.pii_type)}>{span.pii_type}</Badge>
              <span className="text-sm font-mono truncate max-w-[200px]">{span.original}</span>
              <span className="text-muted-foreground text-xs">-&gt;</span>
              <span className="text-sm font-mono text-muted-foreground truncate max-w-[200px]">
                {span.replacement}
              </span>
            </div>
            <label className="flex items-center gap-2 cursor-pointer">
              <span className="text-xs text-muted-foreground">{redact ? "Redact" : "Keep"}</span>
              <button
                type="button"
                role="switch"
                aria-checked={redact}
                disabled={disabled}
                aria-label={`Redact ${span.original}`}
                onClick={() => onToggle(span, !redact)}
                className={`relative inline-flex h-5 w-9 items-center rounded-full transition-colors ${
                  redact ? "bg-green-600" : "bg-muted"
                }`}
              >
                <span
                  className={`inline-block h-4 w-4 rounded-full bg-background transition-transform ${
                    redact ? "translate-x-4" : "translate-x-0.5"
                  }`}
                />
              </button>
            </label>
          </div>
        );
      })}
    </div>
  );
}

function piiTypeBadgeVariant(piiType: string): "default" | "secondary" | "destructive" | "outline" {
  switch (piiType.toLowerCase()) {
    case "email":
    case "phone":
      return "default";
    case "ip_address":
    case "hostname":
      return "secondary";
    case "ssn":
    case "credit_card":
    case "password":
      return "destructive";
    default:
      return "outline";
  }
}
