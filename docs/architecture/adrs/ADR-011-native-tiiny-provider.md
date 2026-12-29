# ADR-011: Native Tiiny Local AI Device Provider

## Status

Accepted

## Context

TRCAA ran local models only through Ollama, which the user installs and runs on the
same computer. Tiiny is a separate local AI device that serves open models over its
OpenAI-compatible API on the user's own network. Users asked for it as a second free
local option, so that a dedicated device can run models while the laptop runs the app.

Tiiny's documented API covers chat completions and model management, but not device
discovery and not how an application should confirm that an address really is a
Tiiny. Discovery (a UDP token, a `device.json` document, and mDNS) is known only from
community reverse-engineering. Tiiny devices serve plain HTTP and sign nothing.

Two requirements pull against each other:

1. A user must be able to find the device without typing an address.
2. The Tiiny provider sends the API key and the user's prompts, so an address must
   not receive them unless it really is a Tiiny. A local OpenAI-compatible proxy on
   the same computer, or a random host on the network, must not be able to collect
   them just because the provider type is `tiiny`.

## Decision

Add a `tiiny` provider type, implemented in `src-tauri/src/tiiny/` and
`src-tauri/src/ai/tiiny.rs`, with a Settings page at Settings > Tiiny.

### Licensing

- Chat, log analysis, RCA, and post-mortem generation are free. `provider_is_cloud()`
  in `commands/ai.rs` returns `false` for `tiiny`, the same as for `ollama`.
- Tool calling requires the `AGENTIC` entitlement, enforced in the backend for every
  chat message that has tools on. This matches Ollama.

### Address rules (`tiiny/net.rs`)

Each request goes only to an IPv4 address that is not loopback, not this computer's
own address, and is one of: private, link-local, the `100.64.0.0/10` overlay VPN range
(only when this computer has an address in it),
or inside a subnet directly attached to this computer (prefix `/8` to `/31`). Host
names, ports, credentials, `https`, and extra path segments are refused.

### Device verification (`tiiny/verify.rs`)

Before the API key is sent:

1. `GET :39218/device.json` must carry the discovery token, a `device_id`, a `TNYM`
   serial, and the address the request went to (VPN range excepted).
2. The `device_id` must equal the device the user confirmed.
3. An anonymous `GET /v1/models` must return `401` with `reason: missing_token`.

Only then is the key sent (`GET /api/v1/models/npu/status`). Redirects are not
followed and the system proxy is not used.

### Discovery (`tiiny/discovery.rs`)

USB peers on `/30` links, a UDP token broadcast on port `39217`, and mDNS
`_gadget._tcp`. Replies only nominate addresses. Each one still passes the address
rules and verification. Nothing secret is sent during discovery, and the Check action
(`identify_tiiny`) is keyless.

### Provider behavior (`ai/tiiny.rs`)

Chat uses `POST /v1/chat/completions` with `app_id: "trcaa"`. Custom endpoint paths and
auth headers from the configuration are ignored. The chosen model must be listed as
loaded before anything is sent. A `200` response carrying an error `code` is a failure.

### Schema

Migration `056_add_ai_providers_device_id` adds `ai_providers.device_id`. The provider
stores the confirmed device, and verification compares against it.

## Consequences

### Positive

- A second free local-model option. Model compute runs on the device rather than on
  the user's computer, and no Ollama install is needed.
- Keyless device checks stop a generic OpenAI-compatible server on the same address
  from receiving the API key or prompts.
- Load and unload actions are audited (`tiiny_model_load`, `tiiny_model_unload`).

### Negative

- Plain HTTP. The API key and prompts are not encrypted on the wire. This is a
  property of the device, and the documentation tells users to use trusted networks
  or a VPN.
- Verification is not identity. A purpose-built imitation of the device protocol
  would pass. The Tiiny devices offer no signature to check.
- Discovery depends on undocumented protocols that a TiinyOS update can break. Manual
  IP entry is the fallback.
- Only part of the platform matrix is verified (see `docs/wiki/Tiiny.md#limits`).

### Neutral

- The provider does not stream. Replies arrive whole, with a 180-second timeout.

## Alternatives Considered

1. **Treat Tiiny as a generic OpenAI-compatible provider.** Rejected. It would allow
   any server at any address to receive the key, and would not give the user device
   discovery or model management.
2. **Require the user to enter a host name.** Rejected. A name can resolve to a
   different address after the check, so names are refused.
3. **Trust headers alone to identify the device.** Rejected. Headers are easy to copy,
   so the checks use the device description and the anonymous-request behavior.
4. **Ship a Tiiny app store listing instead.** Deferred. Store apps run on the device
   (see the inquiry draft in `docs/tiiny-agent-store-inquiry.md`). TRCAA is a desktop
   app, so only a desktop listing is planned for now.
