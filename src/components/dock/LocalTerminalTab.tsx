// Copyright (c) 2025 Shaun Arman
// MIT License - see LICENSE file for details

import {
  LocalTerminalView,
  type LocalTerminalViewData,
} from "@/components/terminal/LocalTerminalView";

/** Re-exported under the historical name; other modules import this type. */
export type LocalTerminalTabData = LocalTerminalViewData;

interface LocalTerminalTabProps {
  data?: LocalTerminalTabData;
  /** Injectable for tests; defaults to the real platform detection. */
  isWindows?: boolean;
}

/**
 * Bottom-dock surface for the local terminal.
 *
 * All xterm/PTY plumbing lives in `LocalTerminalView` and is shared with the
 * full-page `Tools > Terminal` route (`pages/Terminal/TerminalPage`) — this
 * component is deliberately just a placement wrapper so the two surfaces can
 * never drift. The `local-terminal-tab` test id is kept for the existing dock
 * tests and any other caller that keys off it.
 */
export function LocalTerminalTab({ data, isWindows }: LocalTerminalTabProps) {
  return (
    <div className="h-full w-full min-h-0" data-testid="local-terminal-tab">
      <LocalTerminalView data={data} isWindows={isWindows} />
    </div>
  );
}
