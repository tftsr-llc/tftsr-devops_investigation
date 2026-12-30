# ADR-012: Web edition on Tauri's headless runtime

## Status

Accepted.

## Context

The Tiiny Agent Store runs apps as containers that serve a web page. TRCAA is a
Tauri desktop app with several hundred commands.

## Decision

Build the same crate with a `web` feature. `AppRuntime` becomes Tauri's mock
runtime, and a warp server passes HTTP requests to the registered commands with
`tauri::test::get_ipc_response`. In the browser build, Vite aliases replace the
Tauri JavaScript APIs. The desktop build does not enable the feature.

## Consequences

- No command is rewritten or listed twice.
- The design depends on Tauri's `test` module, which Tauri treats as a testing
  aid. A Tauri upgrade can change it; `src-tauri/src/web/tests.rs` covers the path.
- The image still links WebKitGTK, although no window is created.
- Sign-in is opt-in (`TRCAA_WEB_PASSWORD`): the Tiiny is treated as a trusted local
  device. Without it the network is the only boundary around command execution.
