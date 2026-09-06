// Copyright (c) 2025 Shaun Arman
// MIT License - see LICENSE file for details

/**
 * Windows detection for the local terminal tool's shell picker.
 *
 * Design note: the project's `package.json` does not currently depend on
 * `@tauri-apps/plugin-os` (or any other Tauri OS-detection API) — only
 * `plugin-clipboard-manager`, `plugin-dialog`, `plugin-fs`, and
 * `plugin-stronghold` are installed. Adding a new Tauri plugin dependency
 * for a single boolean check was judged not worth it (the security audit
 * for this feature explicitly flags any new dependency), so this falls
 * back to the browser-standard `navigator.platform`/`navigator.userAgent`,
 * which is accurate enough to decide "show the cmd/PowerShell picker or
 * not" — the worst case of a wrong guess is a cosmetic UX hiccup (wrong
 * picker shown), never a security issue, since the backend independently
 * revalidates `shell_choice` against its own allowlist and ignores it
 * entirely on non-Windows regardless of what the frontend thought the
 * platform was.
 */
export function detectIsWindows(): boolean {
  if (typeof navigator === "undefined") return false;

  const platform = navigator.platform ?? "";
  if (/^win/i.test(platform)) return true;

  // `navigator.platform` can be blank/unreliable in some webview contexts;
  // fall back to the user agent string.
  const userAgent = navigator.userAgent ?? "";
  return /windows/i.test(userAgent);
}
