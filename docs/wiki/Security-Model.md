# Security Model

## Threat Model Summary

TRCAA handles sensitive IT incident data including log files that may contain credentials, PII, and internal infrastructure details. The security model addresses:

1. **Data at rest** — Database encryption
2. **Data in transit** — PII redaction before AI send, TLS for all outbound requests
3. **Secret storage** — API keys in Stronghold vault
4. **Audit trail** — Complete log of every external data transmission
5. **Least privilege** — Minimal Tauri capabilities

---

## Database Encryption (SQLCipher AES-256)

Production builds use SQLCipher:
- **Cipher:** AES-256-CBC
- **KDF:** PBKDF2-HMAC-SHA512, 256,000 iterations
- **HMAC:** HMAC-SHA512
- **Page size:** 16384 bytes
- **Key source:** `TRCAA_DB_KEY` (or legacy `TRCAA_DB_KEY`) environment variable

Debug builds use plain SQLite (no encryption) for developer convenience.

Release builds now fail startup if `TRCAA_DB_KEY` (or legacy `TRCAA_DB_KEY`) is missing or empty.

---

## Credential Encryption

Integration tokens are encrypted with AES-256-GCM before persistence:
- **Key source:** `TRCAA_ENCRYPTION_KEY` (or legacy `TRCAA_ENCRYPTION_KEY`) (required in release builds)
- **Key derivation:** SHA-256 hash of key material to a fixed 32-byte AES key
- **Nonce:** Cryptographically secure random nonce per encryption

Release builds fail secure operations if `TRCAA_ENCRYPTION_KEY` (or legacy `TRCAA_ENCRYPTION_KEY`) is unset or empty.

The Stronghold plugin remains enabled and now uses a per-installation salt derived from the app data directory path hash instead of a fixed static salt.

**Database connection SSH tunnel credentials:** `database_connections.ssh_password_encrypted`,
`ssh_private_key_encrypted`, and `ssh_key_passphrase_encrypted` (added in migration 042 —
see [Database](Database.md)) are encrypted with the same `integrations::auth::encrypt_token`
AES-256-GCM helper used above. Decrypted values are only ever used in-process to establish
the SSH tunnel; `commands/database.rs`'s list/get connection paths never return the
decrypted secret to the frontend, only whether a credential is configured.

**Licensing (v4.0.0):** `licensing.license_key_encrypted` (migration 043 — see
[Database](Database.md)) uses the same `integrations::auth::encrypt_token` helper. The
offline license certificate (`licensing.offline_cert`) is stored as plain text — it is a
verifiable signed artifact rather than a bare credential, and SQLCipher already encrypts
the whole database in release builds.

---

## Licensing Cryptography (v4.0.0)

See [Licensing](Licensing.md) for the full design; security-relevant details only below.

**Offline license files** are verified via Ed25519 signature (`ed25519-dalek`, verify-only
— no signing/RNG capability exists client-side). The account's public key is a hardcoded
default in `licensing::commands` (not a secret — it exists specifically to be embedded in
client binaries), overridable via `TRCAA_KEYGEN_PUBLIC_KEY` for testing. Verification
happens fresh on every app launch — a stored certificate is treated as untrusted disk
input each time, never cached as pre-verified. All of signature validity, hardware
fingerprint match, and file-TTL expiry must pass before any entitlement is trusted; a
failure on any single check rejects the whole certificate.

**Online license validation** (`licensing::client`) talks to the self-hosted Keygen
instance over TLS with no response-signature verification (`Keygen-Signature` header) —
a live, directly-connected TLS session already covers this path's threat model (no proxy
chain, no cached/replayed response to defend against). Response signing matters for the
offline path instead, precisely because that certificate has no live channel protecting it.

**Machine activation auth**: our Keygen policies use `authenticationStrategy: LICENSE`
with signed (`ED25519_SIGN`-scheme) keys, which requires the non-standard
`Authorization: License <key>` header — a plain `Bearer <key>` is rejected
(`TOKEN_INVALID`). Confirmed against the live instance before shipping, since generic
Keygen documentation describes Bearer auth for license-key authentication (true only for
simpler, unsigned key schemes).

**Hardware fingerprint** (`licensing::fingerprint`) is derived from the OS platform
identifier (via the `machine-uid` crate) but SHA-256 hashed before use or transmission —
the literal platform UUID is never sent to the licensing server or persisted anywhere.

**Grace-period clock-rollback resistance** (`licensing::grace`): the persisted
"monotonic high-water mark" is anchored to the licensing server's own reported
timestamp, never the local system clock, so winding the local clock backward cannot
extend the 72h offline grace window. See [Licensing](Licensing.md) for the accepted
limitations of this design (it is not a defense against a permanently frozen clock
combined with permanent disconnection — no purely client-side check can be).

---

## PII Redaction

**Mandatory path:** No text can be sent to an AI provider without going through the PII detection and user-approval flow.

```
log file → detect_pii() → user approves spans → apply_redactions() → AI provider
```

- Original text **never leaves the machine**
- Only the redacted version is transmitted
- The SHA-256 hash of the redacted text is recorded in the audit log for integrity verification
- `pii_spans.original_value` is cleared after redaction to avoid retaining raw detected secrets in storage
- See [PII Detection](PII-Detection) for the full list of detected patterns

---

## Audit Log

Every external data transmission is recorded:

```rust
write_audit_event(
    &conn,
    action,       // "ai_send", "publish_to_confluence", etc.
    entity_type,  // "issue", "document"
    entity_id,    // UUID of the related record
    details,      // JSON: provider, model, hashes, log_file_ids
)?;
```

The audit log is stored in the encrypted SQLite database. It cannot be deleted through the UI.

### Tamper Evidence

`audit_log` entries now include:
- `prev_hash` — hash of the previous audit entry
- `entry_hash` — SHA-256 hash of current entry payload + `prev_hash`

This creates a hash chain and makes post-hoc modification detectable.

**Audit entry fields:**
- `action` — what was done
- `entity_type` — type of record involved
- `entity_id` — UUID of that record
- `user_id` — always `"local"` (single-user app)
- `details` — JSON blob with hashes and metadata
- `timestamp` — UTC datetime

---

## Tauri Capabilities (Least Privilege)

Defined in `src-tauri/capabilities/default.json`:

| Plugin | Permissions granted |
|--------|-------------------|
| `dialog` | `allow-open`, `allow-save` |
| `fs` | `read-text`, `write-text`, `read`, `write`, `mkdir` — scoped to app dir and temp |
| `shell` | `allow-open` only |
| `http` | default — connect only to approved origins |

---

## Content Security Policy

```
default-src 'self';
style-src 'self' 'unsafe-inline';
img-src 'self' data: asset: https:;
connect-src 'self'
  http://localhost:11434
  https://api.openai.com
  https://api.anthropic.com
  https://api.mistral.ai
  https://generativelanguage.googleapis.com;
```

HTTP is blocked by default. Only whitelisted HTTPS endpoints (and localhost for Ollama) are reachable.

---

## TLS

All outbound HTTP requests use `reqwest` with certificate verification enabled and a request timeout configured for provider calls.

CI/CD currently uses internal `http://` endpoints for self-hosted Gitea release automation on a trusted LAN. Recommended hardening: migrate runners and API calls to HTTPS with internal certificates.

---

## MCP Server Security

MCP server support introduces external tool execution capabilities. The following controls mitigate the associated risks.

### Auth Value Storage

- Auth tokens (API keys, bearer tokens, OAuth2 access tokens) are encrypted with **AES-256-GCM** before persistence in `mcp_servers.auth_value`.
- Encryption uses the same key derivation as integration credentials (`TRCAA_ENCRYPTION_KEY` (or legacy `TRCAA_ENCRYPTION_KEY`) → SHA-256 → 32-byte AES key).
- Random 96-bit nonce per encryption operation.
- Format: `base64(nonce || ciphertext || tag)`.

### Server-Side Response Scrubbing

- `list_mcp_servers` and all CRUD commands set `auth_value = None` before returning to the frontend.
- The encrypted ciphertext never reaches the WebView layer.
- Decryption only occurs internally when establishing a connection (discovery) or executing a tool call.

### Audit Trail

- `write_audit_event` is called **before** every MCP tool execution with:
  - `action`: `"mcp_tool_call"`
  - `entity_type`: `"mcp_tool"`
  - `entity_id`: the tool key being invoked
  - `details`: JSON containing server ID, tool name, and argument hash
- This provides a complete, tamper-evident record of all external tool invocations.

### PII Scan on Arguments

- Before dispatching a tool call, the arguments JSON is scanned through the PII detection pipeline.
- If PII is detected, a **non-blocking warning** is surfaced to the user.
- This prevents inadvertent leakage of credentials, email addresses, or IP addresses to external MCP servers.

### Stdio Transport Path Validation

- `build_stdio_transport()` rejects any `command` that is not an absolute path.
- This prevents:
  - Path traversal attacks (e.g., `../../malicious`)
  - Reliance on `$PATH` resolution which could be manipulated
  - Unintended execution of relative-path binaries

### Network Boundaries

- HTTP transport uses `reqwest` with TLS certificate verification for HTTPS endpoints.
- stdio transport communicates only with locally spawned processes (no network exposure).
- MCP server URLs should be added to the Content Security Policy `connect-src` if fetched from the WebView layer.
- Tiiny devices are the one plain-HTTP exception. Requests are made from Rust (`reqwest`, not the WebView), and only to verified local-network addresses. See [Tiiny Device Trust Boundary](#tiiny-device-trust-boundary).

### Cascade Deletes

- Removing an MCP server cascades to delete all associated `mcp_tools` and `mcp_resources` records.
- The live connection is also removed from the in-memory connection pool.
- No orphaned tool definitions can persist after server removal.

---

## Tiiny Device Trust Boundary

The Tiiny provider sends the device API key and the user's prompts over **plain HTTP**.
The device serves no TLS. The controls below limit where those bytes can go. They do
not encrypt them, and they do not prove the device's identity.

| Control | Where | What it prevents |
|---------|-------|------------------|
| Address rules: IPv4 only, no host names, no ports, no `https`, no extra paths | `tiiny/net.rs` | DNS rebinding after the check; sending to an unexpected service |
| Loopback and own-address refusal | `tiiny/net.rs` | A local OpenAI-compatible proxy (for example LiteLLM on `localhost`) posing as a Tiiny |
| Private, link-local, directly attached subnets, or `100.64.0.0/10` when this computer has an address there | `tiiny/net.rs` | Routing the key and prompts to an arbitrary public host |
| Keyless device description check (`device.json`, discovery token, `TNYM` serial, claimed address) | `tiiny/verify.rs` | A generic server at a chosen address |
| Confirmed `device_id` must match | `tiiny/verify.rs`, `ai/tiiny.rs` | A different device answering at a previously confirmed address |
| Anonymous `/v1/models` must return `401` with `reason: missing_token` | `tiiny/verify.rs` | A server that does not behave like the device |
| Key sent only after the above pass | `tiiny/verify.rs`, `ai/tiiny.rs` | Leaking the key to an unverified address |
| No redirects, no system proxy | `tiiny/verify.rs` (`http_client`) | A redirect to another host; a proxy seeing the request |
| Reply sizes are capped and verification requests time out after 10 s | `tiiny/verify.rs` | A faulty or hostile host exhausting memory or stalling |
| Every address claiming a device is shown, with a warning on duplicates | `tiiny/discovery.rs`, `Settings/Tiiny.tsx` | A copied device ID silently replacing the real device in the list |
| Model IDs must match a chat model the device listed | `tiiny/client.rs` | Path injection into the load or unload URL |
| Load and unload audited | `commands/tiiny.rs` | Untracked changes to device memory |

**Residual risks (accepted, documented):**

- Traffic is unencrypted on the local network. Users are told to use trusted networks
  or a VPN. A passive observer on the same network can read prompts and the key.
- The checks are not proof of identity. The device signs nothing, so a purpose-built
  imitation that serves the same endpoints from another machine, virtual machine or
  container would pass. Treat the device as a trusted
  peer on a trusted network.
- Discovery traffic (UDP token on port `39217`, mDNS) is unauthenticated by design.
  Replies only nominate addresses; each still passes the rules and checks above, and
  no secret is sent during discovery.
- The description document is read with a 64 KB cap, and a reply that is not JSON is
  refused.

See [Tiiny](Tiiny#limits) and [ADR-011](../architecture/adrs/ADR-011-native-tiiny-provider.md).

---

## Infra Secrets (trcaa-website — HashiCorp Vault)

Distinct from the Tauri app's own secret storage (Stronghold/SQLCipher above)
— this covers the deployed website/GLPI/Directus/SSO infra under
`trcaa-website/infra/`, which previously relied on plaintext, gitignored
`.env` files on the Docker host.

- **Backend:** self-hosted HashiCorp Vault, 3-node Raft (integrated storage)
  cluster across 172.0.0.100 / 172.0.0.29 / 172.0.0.30, reachable at
  `vault.tftsr.com`. Full topology, bootstrap, and runbooks:
  `trcaa-website/infra/vault/README.md`.
- **Secret organization:** two KV-v2 mounts — `trcaa/` (this project) and
  `tftsr/` (scaffold for unrelated future projects), never shared.
- **Runtime delivery:** a Vault Agent process (AppRole auth, CIDR-bound to
  172.0.0.100) renders `trcaa/data/*` directly into the same `.env` filenames
  the existing compose stacks already read via `env_file:` — no app compose
  file needed to change shape.
- **Unseal:** automatic via a dedicated single-node Transit Vault
  (`vault-seal`, 172.0.0.29:8210) — no unseal keys or scripts on disk
  anywhere in the main cluster's path. `vault-seal` itself is still manually
  (Shamir) unsealed by design, to avoid reintroducing a plaintext-key
  automation problem.
- **Human admin access:** Keycloak OIDC, bound to the `master` realm
  (idm.tftsr.com) — deliberately separate from the `trcaa` realm used for
  end-user/staff SSO elsewhere in this infra. A `vault-admins` Vault identity
  group is aliased to a Keycloak `Administrators` group in `master`; members
  get the `admin-full` policy (full access, including `sudo`).
- **Legacy instance:** an undocumented, bare-metal Vault instance was found
  already running on 172.0.0.100 during this rollout (file storage, no HA,
  no IaC) and was decommissioned (archived, not migrated) — see
  `trcaa-website/infra/vault/docs/decommission-legacy-vault.md`.

---

## Security Checklist for New Features

- [ ] Does it send data externally? → Add audit log entry
- [ ] Does it handle user-provided text? → Run PII detection first
- [ ] Does it store secrets? → Use Stronghold, not the SQLite DB
- [ ] Does it need filesystem access? → Scope the fs capability
- [ ] Does it need a new HTTP endpoint? → Add to CSP `connect-src`
- [ ] Does it add a new provider endpoint? → Avoid query-param secrets, use auth headers

## Evidence collection over SSH

No credential is sent until the server's host key matches a fingerprint you confirmed or an entry in `~/.ssh/known_hosts`. A changed key is refused. The collector is checked by SHA-256 after upload and runs with a fixed `PATH`; its temporary directory is removed afterwards. Some artifacts run the target's own programs, and a compromised target can forge its results.

Archives are stored encrypted (AES-256-GCM, in pieces) with a key separate from the one for tokens, and checked against their SHA-256 before use. The AI can read one only after you have downloaded a copy. Downloads, AI reads, host key confirmations and every collection attempt are audited.
