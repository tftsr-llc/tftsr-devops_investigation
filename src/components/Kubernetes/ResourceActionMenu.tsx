import React from "react";
import { createPortal } from "react-dom";
import { MoreHorizontal } from "lucide-react";
import { Button } from "@/components/ui";

export interface ResourceAction {
  label: string;
  icon: React.ElementType;
  onClick: () => void;
  variant?: "default" | "destructive";
  disabled?: boolean;
  hidden?: boolean;
}

interface ResourceActionMenuProps {
  actions: ResourceAction[];
  triggerLabel?: string;
}

// Matches the menu's own w-48 Tailwind class below.
const MENU_WIDTH = 192;
const VIEWPORT_MARGIN = 8;
const TRIGGER_GAP = 4;

export function ResourceActionMenu({ actions, triggerLabel = "Actions" }: ResourceActionMenuProps) {
  const [open, setOpen] = React.useState(false);
  const [position, setPosition] = React.useState<{ top: number; left: number } | null>(null);
  const ref = React.useRef<HTMLDivElement>(null);
  const contentRef = React.useRef<HTMLDivElement>(null);

  const visible = actions.filter((a) => !a.hidden);

  // Positions the portaled menu against the viewport, not the nearest
  // scrollable ancestor — that ancestor no longer clips it once portaled.
  const updatePosition = React.useCallback(() => {
    if (!ref.current) return;
    const triggerRect = ref.current.getBoundingClientRect();
    const menuHeight = contentRef.current?.offsetHeight ?? 0;

    let top = triggerRect.bottom + TRIGGER_GAP;
    if (menuHeight > 0 && top + menuHeight > window.innerHeight - VIEWPORT_MARGIN) {
      top = triggerRect.top - menuHeight - TRIGGER_GAP;
    }
    top = Math.max(VIEWPORT_MARGIN, top);

    let left = triggerRect.right - MENU_WIDTH;
    left = Math.max(VIEWPORT_MARGIN, Math.min(left, window.innerWidth - MENU_WIDTH - VIEWPORT_MARGIN));

    setPosition({ top, left });
  }, []);

  React.useLayoutEffect(() => {
    if (!open) {
      setPosition(null);
      return;
    }
    updatePosition();
  }, [open, updatePosition]);

  React.useEffect(() => {
    if (!open) return;
    const reposition = () => updatePosition();
    // capture: true so scrolling on any ancestor (not just window) is caught.
    window.addEventListener("scroll", reposition, true);
    window.addEventListener("resize", reposition);
    return () => {
      window.removeEventListener("scroll", reposition, true);
      window.removeEventListener("resize", reposition);
    };
  }, [open, updatePosition]);

  React.useEffect(() => {
    if (!open) return;
    const handler = (e: MouseEvent) => {
      const target = e.target as Node;
      const insideTrigger = ref.current?.contains(target) ?? false;
      const insideContent = contentRef.current?.contains(target) ?? false;
      if (!insideTrigger && !insideContent) {
        setOpen(false);
      }
    };
    document.addEventListener("mousedown", handler);
    return () => document.removeEventListener("mousedown", handler);
  }, [open]);

  if (visible.length === 0) return null;

  return (
    <div ref={ref} className="relative inline-block text-left">
      <Button
        variant="ghost"
        size="sm"
        aria-label={triggerLabel}
        onClick={(e) => {
          e.stopPropagation();
          setOpen((v) => !v);
        }}
      >
        <MoreHorizontal className="h-4 w-4" />
      </Button>

      {open &&
        createPortal(
          <div
            ref={contentRef}
            style={{
              position: "fixed",
              top: position?.top ?? -9999,
              left: position?.left ?? -9999,
              visibility: position ? "visible" : "hidden",
            }}
            className="z-50 w-48 rounded-md border bg-card shadow-lg"
          >
            <div className="py-1">
              {visible.map((action, idx) => {
                const Icon = action.icon;
                return (
                  <button
                    key={idx}
                    disabled={action.disabled}
                    onClick={(e) => {
                      e.stopPropagation();
                      setOpen(false);
                      action.onClick();
                    }}
                    className={[
                      "flex w-full items-center gap-2 px-3 py-2 text-sm transition-colors",
                      action.disabled
                        ? "cursor-not-allowed opacity-50"
                        : "cursor-pointer hover:bg-accent hover:text-accent-foreground",
                      action.variant === "destructive"
                        ? "text-destructive hover:text-destructive"
                        : "text-foreground",
                    ]
                      .filter(Boolean)
                      .join(" ")}
                  >
                    <Icon className="h-4 w-4 shrink-0" />
                    {action.label}
                  </button>
                );
              })}
            </div>
          </div>,
          document.body
        )}
    </div>
  );
}
