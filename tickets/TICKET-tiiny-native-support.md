# TICKET: Native support for the Tiiny local AI device

## Description

Add Tiiny, a separate local AI device, as a second free local-model option beside
Ollama. Chat, log analysis, and RCA are free. Agentic tool calling needs the
`AGENTIC` entitlement, the same as Ollama.

The device serves an OpenAI-compatible API over plain HTTP on the user's network.
Its vendor documentation is at https://dev.tiiny.ai/. Discovery (UDP token, device
description, mDNS) is not in the vendor documentation and comes from community
reverse-engineering. The device signs nothing, so the app can only check behavior.

Requirements from the user:

- Auto-detect the device like the vendor's own apps do, with manual IP entry as the
  fallback.
- Verify that the address is really a Tiiny before the API key or any prompt is sent.
  A local OpenAI-compatible proxy must not be able to receive them under the `tiiny`
  provider type.
- Document the feature in all project documentation.
- Open question: a desktop listing in the Tiiny Agent Store. See
  `docs/tiiny-agent-store-inquiry.md`.

## Acceptance Criteria

- [ ] A `tiiny` provider exists alongside Ollama and is listed under AI Providers.
- [ ] Settings > Tiiny finds devices (USB, UDP, mDNS) and accepts a typed IPv4
      address, checked without sending a key.
- [ ] Loopback, this computer's own addresses, host names, `https`, ports, and extra
      paths are refused before any request.
- [ ] The API key is never sent before the device description, device ID match and
      anonymous-request checks pass.
- [ ] Chat, log analysis, RCA and post-mortem work on a loaded model without a license.
- [ ] Tool calling is offered only with the `AGENTIC` entitlement and a model that
      reports `Tool Use`. The backend enforces the entitlement on each message.
- [ ] Models can be loaded and unloaded from the app, after confirmation, and each
      action is written to the audit log.
- [ ] Migration 056 adds `ai_providers.device_id`.
- [ ] Documentation covers setup, the key, discovery, firewall and macOS permissions,
      limits, and troubleshooting: `docs/wiki/Tiiny.md`, ADR-011, and updates to the
      README, wiki, architecture docs, and `CLAUDE.md`.

## Work Implemented

- Backend module `src-tauri/src/tiiny/`:
  - `net.rs`: address parsing and rules, USB peer and broadcast computation.
  - `discovery.rs`: USB, UDP and mDNS candidate discovery.
  - `verify.rs`: device description, device ID, anonymous, and key checks.
  - `client.rs`: session, model status, load (`/start`) and unload (`/stop`).
  - `testing.rs`: test-only fake device.
- Provider `src-tauri/src/ai/tiiny.rs`: chat and model listing, each after verification.
- Tauri commands `src-tauri/src/commands/tiiny.rs`: `discover_tiiny`, `identify_tiiny`,
  `get_tiiny_status`, `load_tiiny_model`, `unload_tiiny_model`, with audit entries.
- `commands/ai.rs`: `provider_is_cloud()` returns `false` for `tiiny`. Tool-calling
  detection uses a larger token budget for `tiiny`.
- Migration `056_add_ai_providers_device_id` and the `device_id` field on
  `ProviderConfig`. The manual `Debug` implementation still redacts the API key.
- Frontend: `src/pages/Settings/Tiiny.tsx`, route `/settings/tiiny`, the Tiiny entry
  in the AI Providers type list, typed wrappers in `src/lib/tauriCommands.ts`.
- `src-tauri/Info.plist`: `NSLocalNetworkUsageDescription` and Bonjour service
  `_gadget._tcp`.
- Ignored live test `src-tauri/tests/tiiny_live.rs` (needs a device and `TIINY_API_KEY`).
- Documentation: see the Acceptance Criteria.

## Testing Needed

Automated (run in the worktree):

- [x] `cargo test --manifest-path src-tauri/Cargo.toml tiiny` (address rules, device
      verification refusals, key not sent on failed checks, load/unload ID checks,
      discovery merge, provider chat and model listing against mocks).
- [x] `cargo test --manifest-path src-tauri/Cargo.toml commands::ai` (provider
      classification and entitlement behavior).
- [x] `npm run test:run` (`tests/unit/tiinySettings.test.tsx`,
      `tests/unit/aiProvidersTiiny.test.tsx`).
- [x] `npx tsc --noEmit`, `cargo fmt --check`, `cargo clippy -- -D warnings`.
- [ ] Migration applies on an existing database that has `ai_providers` rows.

Live (needs a Tiiny on the test network):

- [x] Device description and UDP discovery over USB and Wi-Fi, unicast and broadcast.
- [x] Model load and unload on port 80; chat and tool calling with `openai/gpt-oss-20b`.
- [ ] mDNS discovery.
- [ ] The app itself (`cargo tauri dev`): find, confirm, load, triage chat, log analysis,
      one tool call, unload. So far only the backend has run against a device.
- [ ] VPN access (for example, an overlay VPN address in `100.64.0.0/10`).
- [ ] Windows and Linux hosts: discovery, firewall behavior, and connection.
- [ ] macOS release build: the Local Network permission prompt appears and discovery
      works after it is granted, and denial falls back to manual IP entry.
- [ ] Licensing: without `AGENTIC`, chat works and tools are not sent; with it, tools
      run and the backend refuses a tool-calling message when it is absent.
- [ ] A TiinyOS update: rerun discovery and the device checks.

Security review:

- [x] Security-engineer review done; its findings are fixed with regression tests.
