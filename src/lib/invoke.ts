// Copyright (c) 2025 Shaun Arman
// MIT License - see LICENSE file for details

import { invoke as tauriInvoke } from "@tauri-apps/api/core";

/** Backend error string prefix emitted by the Rust entitlement guards
 * (`guard::require`). The wrapper below routes these to the registered
 * handler as a safety net for any paid surface the UI didn't gate. */
const ENTITLEMENT_PREFIX = "ENTITLEMENT_REQUIRED:";

type Handler = (code: string) => void;
let handler: Handler | null = null;

/** Registered once by a top-level React component so the wrapper can react to
 * an entitlement error (toast + navigate) without the invoke layer importing
 * React/router. Returns an unsubscribe. */
export function setEntitlementErrorHandler(fn: Handler): () => void {
  handler = fn;
  return () => {
    if (handler === fn) handler = null;
  };
}

/** Extracts the entitlement code from a backend error of the form
 * `ENTITLEMENT_REQUIRED:<CODE>` (Tauri surfaces command `Err(String)` as the
 * rejection value). Returns null for any other error. */
export function entitlementCodeFromError(err: unknown): string | null {
  const msg = typeof err === "string" ? err : err instanceof Error ? err.message : String(err);
  const idx = msg.indexOf(ENTITLEMENT_PREFIX);
  if (idx === -1) return null;
  return msg.slice(idx + ENTITLEMENT_PREFIX.length).trim().split(/\s/)[0] || null;
}

/**
 * Drop-in replacement for Tauri's `invoke` that intercepts entitlement
 * errors: it notifies the registered handler, then re-throws so existing
 * per-call error handling is unchanged. Every command path in the app goes
 * through this (only four modules import invoke directly).
 */
export async function invoke<T>(cmd: string, args?: Record<string, unknown>): Promise<T> {
  try {
    // Preserve call arity — passing an explicit `undefined` second arg would
    // change `toHaveBeenCalledWith(cmd)` semantics and Tauri's own dispatch.
    return await (args === undefined ? tauriInvoke<T>(cmd) : tauriInvoke<T>(cmd, args));
  } catch (err) {
    const code = entitlementCodeFromError(err);
    if (code && handler) handler(code);
    throw err;
  }
}
