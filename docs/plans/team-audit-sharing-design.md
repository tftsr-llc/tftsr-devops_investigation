# Design — Team Shared Audit Trail (LAN) · Phase 7 (`TEAM_AUDIT`)

**Status:** IMPLEMENTED (phases 7a–7g) on branch `feat/licensing-v4`. Signed off
with PSK transport (§18.1). User guide: `docs/wiki/team-audit.md`.
**Repo:** `tftsr-devops_investigation` (branch `feat/licensing-v4`).
**Entitlement:** `Entitlement::TeamAudit` → `TEAM_AUDIT` (already defined in
`src-tauri/src/licensing/guard.rs`; app already renders a locked-feature panel).

---

## 1. Context & goal

TRCAA is desktop-first and air-gap-friendly: each install keeps a local,
SQLCipher-encrypted DB with a **SHA-256 hash-chained `audit_log`**
(`src-tauri/src/audit/log.rs`) and investigation history in the `issues` table
(plus `resolution_steps`, `timeline_events`, `documents`, `five_why` data).

The Team tier's headline feature is that **app instances on the same LAN discover
each other and share their audit trail + incident history read-only**, so a team
sees each other's investigations — with **no central server** (consistent with
the product identity). This document designs that subsystem for sign-off.

## 2. Goals / non-goals

**Goals**
- Zero-config peer discovery on the local network.
- Mutually-authenticated, encrypted peer channels — same-team only.
- Read-only replication of each peer's audit chain + incident history, with
  **tamper-evidence preserved** (chain verified on receipt).
- Entire subsystem gated on `TEAM_AUDIT`; invisible/inert when unentitled.
- Opt-in per install; every share action logged to the local audit trail.

**Non-goals**
- No cross-machine *write* / merge — peers are read-only mirrors, not a shared
  writable store.
- No WAN/cloud sync, no relay/central server, no account system.
- No editing a teammate's records locally.
- Not a real-time collaboration/CRDT system — eventually-consistent pull sync.

## 3. Threat model & security requirements

Assume a hostile LAN (untrusted Wi-Fi, other tenants). Requirements:

1. **Same-team gate.** A node only pairs with nodes that hold **the same Team
   license key**. The key is never transmitted; membership is proven by an HMAC
   challenge over a key derived from it.
2. **No key disclosure.** mDNS TXT records and pairing traffic reveal only a
   *non-reversible* team id, never the license key.
3. **Mutual authentication + confidentiality.** All peer traffic is TLS 1.3
   (`rustls`, already a dep). Certs are self-signed per install and **pinned on
   first pairing (TOFU)** with an out-of-band-comparable short fingerprint.
4. **Tamper-evidence.** Replicated audit chains are verified link-by-link
   (`prev_hash`/`entry_hash`) on import; a break is surfaced, not hidden.
5. **Explicit consent.** Discovery does not broadcast, and no data is shared,
   unless the user enables sharing *and* confirms each new peer (TOFU prompt).
6. **Least data.** Only audit + incident history is shared — never credentials,
   AI keys, PII spans, integration configs, or the license key.
7. **Fail safe.** Any verification failure (HMAC, cert pin, chain) aborts the
   session and is logged; unentitled/free builds never broadcast or respond.

## 4. Architecture overview

```
                 ┌──────────── Node A (entitled, sharing on) ────────────┐
 mDNS  _trcaa-   │  discovery(mdns-sd)  pairing(HMAC+TOFU)  sync(TLS pull) │
 team._tcp  ◄────┤  team_pubid in TXT   derive from license  read-only     │
                 │  team_server (rustls listener, pinned-cert verifier)    │
                 │  peer store: peer_nodes / peer_audit_log / peer_issues  │
                 └─────────────────────────────────────────────────────────┘
                          ▲ discover + pair + pull (mutual)  ▼
                 ┌──────────── Node B (same license key) ─────────────────┐
```

Four cooperating pieces, all under a new `src-tauri/src/team/` module:
`identity` (key derivation), `discovery` (mDNS), `transport` (TLS + pinning),
`sync` (protocol + chain verify), plus `store` (peer tables) and `commands`
(Tauri surface). A background supervisor task owns discovery + the listener +
periodic pulls; it starts only when entitled **and** sharing is enabled.

## 5. Team identity & key derivation

From the decrypted Team license key `K` (already retrievable via
`licensing::commands` + `secure_storage`):

```
ikm       = K
team_root = HKDF-SHA256(ikm=K, salt="trcaa-team-v1", info="root")      // 32B, secret
team_pubid= HMAC-SHA256(team_root, "public-id")  → hex[..16]           // advertised, non-reversible
pair_key  = HKDF-Expand(team_root, info="pairing")                     // 32B, secret
```

- `team_pubid` goes in the mDNS TXT record so only same-team nodes bother to
  pair. It is an HMAC output — knowing it does **not** yield `K`.
- `pair_key` is the shared secret for the pairing challenge (never sent).
- All values are recomputed in memory from the license key; nothing new persisted
  except the resulting pinned-peer records.

## 6. Discovery (mDNS / DNS-SD)

- Crate: **`mdns-sd`** (pure-Rust, no C deps — fits the SQLCipher/rustls stack).
- Service type: `_trcaa-team._tcp.local.`
- Advertised TXT: `pubid=<team_pubid>`, `name=<user-chosen display name>`,
  `node=<stable per-install node id (uuid v7)>`, `proto=1`, `fp=<cert-fp-short>`.
- Advertised port: the TLS listener's ephemeral port.
- A node **only advertises when** entitled + sharing enabled. It filters
  discovered peers to matching `pubid`; non-matching services are ignored.
- Loopback/self is filtered by `node` id.

## 7. Pairing & trust (PSK Noise handshake + static-key TOFU)

**Decision (signed off): PSK transport — no certificates.** Trust is established
by the Noise handshake itself; there is no separate HMAC challenge.

On discovering a same-`pubid` peer not yet paired:

1. **Noise `XXpsk3` handshake** (see §8) keyed by `pair_key`. Completing it
   proves **both** ends hold the same Team license key (a party without the PSK
   cannot produce valid handshake MACs — the handshake aborts). This *is* the
   same-team membership proof; no key material is ever on the wire.
2. **Static-key TOFU pin.** The `XX` pattern exchanges each node's **static
   X25519 public key** inside the (already PSK-authenticated, encrypted)
   handshake. On first contact the app shows the peer's display name + a short
   fingerprint of its static public key and asks the user to confirm; on confirm
   the peer + pinned static key are written to `peer_nodes`.
3. Subsequent connections require the **pinned static key** — a changed key →
   hard fail + re-confirm prompt (SSH known-hosts model). The PSK still gates
   membership on every connection, so a leaked/rotated license key revokes access
   fleet-wide on the next handshake.

This keeps the same-team gate (PSK) **and** a pinnable per-peer identity (static
key) without any certificate management.

## 8. Transport

- **Noise Protocol Framework** via the **`snow`** crate (pure-Rust, audited),
  pattern **`Noise_XXpsk3_25519_ChaChaPoly_BLAKE2s`**, over `tokio` TCP.
- **PSK** = `pair_key` (HKDF from the license key, §5) mixed at position 3.
- Each install generates a persistent **static X25519 keypair** (the node
  identity) via `snow`'s keygen, stored in the app data dir (key file `0600`,
  encrypted at rest with the existing AES-256-GCM secure-storage helper). Its
  public-key fingerprint is the pin identity.
- Mutual auth = the PSK (both must hold it) + the pinned static public key (each
  end checks the peer's static key against `peer_nodes` after the handshake;
  unknown keys are accepted only during an in-progress pairing awaiting user
  confirmation).
- After the handshake, the established Noise transport state encrypts/authenticates
  small **length-prefixed JSON frames** (request/response); version negotiated
  (`proto=1`). Forward secrecy comes from the ephemeral DH in the handshake.
- `rustls` is untouched (still used elsewhere); the team channel is Noise-only.

## 9. Sync protocol (read-only pull)

Eventually-consistent **pull** model (each node pulls from paired peers on a
timer + on discovery):

- `HELLO` → `{node, name, proto, entitled:true}`; both confirm entitlement.
- `AUDIT_SINCE {after_seq}` → peer streams `audit_log` rows with seq > high-water
  in chain order; importer **verifies each `entry_hash` and `prev_hash` links**
  against the previously-imported row for that origin before committing.
- `ISSUES_SINCE {after_updated}` → peer streams issue history (issue +
  resolution_steps + timeline_events + documents metadata) updated since the
  high-water mark; imported into `peer_*` tables keyed by origin.
- High-water marks per (peer node, datatype) in `peer_nodes`/a `peer_sync_state`
  table; resumable and idempotent (re-pull is a no-op via PK on origin+id).
- **Chain break handling:** if a replicated audit chain fails verification, the
  import stops at the last good row, the peer is flagged `chain_error`, and the
  UI surfaces it — tamper-evidence is preserved, never silently repaired.

## 10. Data model (new tables, additive migration)

All additive `CREATE TABLE IF NOT EXISTS` in `db/migrations.rs`; local data
untouched. Peer data is quarantined in `peer_*` tables (read-only in the app):

- `peer_nodes(node_id PK, display_name, cert_fp_pinned, first_seen, last_seen,
  paired INTEGER, status, last_error)`
- `peer_audit_log(origin_node_id, id, timestamp, action, entity_type, entity_id,
  user_id, details, prev_hash, entry_hash, PRIMARY KEY(origin_node_id, id))`
- `peer_issues(origin_node_id, id, …issue columns…, PRIMARY KEY(origin_node_id, id))`
  and matching `peer_resolution_steps` / `peer_timeline_events` /
  `peer_documents` (metadata; no attachment blobs in v1).
- `peer_sync_state(origin_node_id, datatype, high_water, updated_at,
  PRIMARY KEY(origin_node_id, datatype))`

Every table carries `origin_node_id` so multiple peers coexist and are
filterable; nothing here is ever presented as locally-editable.

## 11. Entitlement gating & consent

- A `team_enabled` setting (default **off**) plus `guard::require(TeamAudit)` on
  **every** team command and at supervisor start. If unentitled → no advertise,
  no listen, no connect; discovery task exits.
- Enabling sharing, pairing a peer, and starting/stopping the service each write
  a local `audit_log` event (`team_*`).
- Frontend gates the Team page with the existing `RequireEntitlement`
  (`TEAM_AUDIT`) wrapper; the nav item shows the lock badge when unentitled.

## 12. Backend surface (Tauri commands + state)

New `AppState` field: `team: Arc<TeamHandle>` (supervisor control: start/stop,
peer registry, channels). Commands (all `guard::require(TeamAudit)`-gated):

- `team_status()` → `{enabled, running, node_id, display_name, entitled}`
- `team_set_enabled(bool)` — starts/stops the supervisor; logs to audit
- `team_set_display_name(String)`
- `team_list_peers()` → discovered + paired peers with status
- `team_pair_peer(node_id, confirm_fp)` — completes TOFU pin
- `team_unpair_peer(node_id)` — removes pin + optionally purges that peer's data
- `team_list_peer_audit(origin_node_id, filter)` / `team_list_peer_issues(…)` /
  `team_get_peer_issue(origin_node_id, id)` — read-only browsers
- `team_verify_peer_chain(origin_node_id)` → chain-integrity report

## 13. Frontend (Team activity page)

- New route `/team` behind `RequireEntitlement TEAM_AUDIT`.
- **Sharing toggle** (opt-in) + display-name field + this node's short fingerprint.
- **Peer list:** discovered (with *Pair* → confirmation modal showing name + short
  fingerprint) and paired (status: syncing / ok / chain-error / cert-changed).
- **Teammate browser:** read-only audit-log and incident/issue views per peer,
  reusing existing audit/issue list components with an `origin` filter and a
  clear "read-only — teammate <name>" banner.
- Vitest for the state matrix (unentitled, enabled-off, discovering, pairing,
  paired-ok, chain-error).

## 14. Failure modes / edge cases

- Two installs, same key, same host (dev/test) → distinguished by `node` id + port.
- License lapses → supervisor stops on next `require` failure; peer data retained
  read-only but no new sync.
- Cert rotation / reinstall → pin mismatch → re-pair prompt (no silent trust).
- Clock skew → sync keys off sequence/high-water, not wall clock, for audit.
- Large history → paged streaming + high-water resume; never blocks the UI thread.
- Malicious peer feeding a bad chain → verification stops import, flags peer.

## 15. Testing strategy

- **Unit:** HKDF/HMAC derivation vectors; pairing challenge (accept/reject,
  constant-time); chain verification (valid, reordered, tampered, forked);
  high-water resume/idempotency; cert-pin verifier (match/mismatch).
- **Integration:** two in-process nodes with distinct data dirs + a loopback
  transport harness — full discover→pair→pull→verify, plus a tamper-injection
  test asserting the chain error surfaces and import halts. (mDNS is abstracted
  behind a `Discovery` trait so the integration test injects peers directly.)
- **Frontend:** vitest for the Team page states.
- **Manual:** two machines on one LAN (documented in `docs/wiki/`).
- **No stubs / 100% green** per the standing rule; enforcement matrix extended.

## 16. Dependencies to add (`src-tauri/Cargo.toml`)

- `mdns-sd` — pure-Rust mDNS/DNS-SD discovery.
- `snow` — Noise Protocol Framework (PSK transport, static-key identity, AEAD).
- `hmac`, `hkdf` (RustCrypto; `sha2` already present) — key derivation.
- `if-addrs` (or rely on `mdns-sd`'s interface handling) — LAN interface scan.

All pure-Rust / vendored-friendly, consistent with the existing stack; no new
system libraries. (No `rcgen`/cert tooling — PSK/Noise transport, per sign-off.)

## 17. Implementation phases (each: code → tests green → checkpoint)

- **7a — identity + store + migrations:** key derivation, `peer_*` tables,
  `Discovery`/`Transport` traits, no networking yet. Unit-tested.
- **7b — transport + pairing:** rustls listener/dialer, cert gen + pinning
  verifier, HMAC pairing handshake. Unit + loopback integration.
- **7c — sync + chain verification:** pull protocol, importers, high-water,
  tamper-evidence. Two-node integration test.
- **7d — discovery:** mDNS advertise/browse behind the trait; supervisor task.
- **7e — Tauri commands + gating + audit logging.**
- **7f — frontend Team page + vitest.**
- **7g — docs (`docs/wiki/team-audit.md`), manual two-machine test, release notes.**

Phases land sequentially with a green build/test checkpoint between each, per the
phased-execution rule.

## 18. Open decisions

1. **Transport auth:** ✅ **RESOLVED (signed off) — PSK, no certs.** Implemented
   as a Noise `XXpsk3` channel: PSK (from the license key) gates same-team
   membership; the exchanged static X25519 key is TOFU-pinned per peer. See §7–§8.
2. **Attachment blobs:** v1 shares issue/audit + document **metadata** only, not
   binary attachments (images/log files). *Proposed: metadata-only in v1; blobs
   later.* Confirm acceptable.
3. **Auto-pair within a team:** require the per-peer TOFU confirm (proposed) vs.
   auto-trust any node proving the HMAC challenge. *Proposed: explicit TOFU
   confirm — safer on hostile LANs.*
4. **Sharing default:** off (opt-in) — proposed and assumed by the plan.
5. **Scope of shared issues:** all issues vs. a user-selectable subset. *Proposed:
   all, with a global sharing toggle; per-issue exclusion is a later refinement.*
