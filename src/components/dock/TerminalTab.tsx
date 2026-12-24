import React from "react";
import { ShellTab, type ShellTabData } from "@/components/dock/ShellTab";

export type TerminalTabData = ShellTabData;

interface TerminalTabProps {
  data: TerminalTabData;
}

/**
 * In-dock wrapper around the real, PTY-backed generic shell (ShellTab).
 * Kept as a thin named alias so `BottomPanel`'s dispatcher and the
 * `BottomPanelTabType.TERMINAL` tab type don't need to change.
 */
export function TerminalTab({ data }: TerminalTabProps) {
  return <ShellTab data={data} />;
}
