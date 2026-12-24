# Design — Enterprise Audit/History Offload to Customer PostgreSQL · Phase 8 (`AUDIT_OFFLOAD`)

**Status:** IMPLEMENTED (8a–8d) on branch `feat/licensing-v4`.
**Entitlement:** `Entitlement::AuditOffload` → `AUDIT_OFFLOAD`.
**User guide:** `docs/wiki/audit-offload.md`.

## Goal

The Enterprise tier continuously mirrors this install's **audit trail + incident
history** to a **customer-provided PostgreSQL** server (their infra, their
retention/compliance controls) — append-only, TLS, and with the audit hash chain
preserved so integrity is verifiable server-side.

## Non-goals

- No read-back / two-way sync; the customer PG is a write-only mirror.
- Not real-time — an outage-tolerant background worker with local high-water marks.
- Local operation is untouched when offload is off, and local writes are **never**
  blocked or lost by offload (best-effort, catch-up on reconnect).

## Architecture

- **`OffloadSink` trait** — `ensure_schema`, `ping`, `write_audit`, `write_issues`.
  Real **`PgSink`** uses `sqlx` (Postgres + native-tls; TLS via `sslmode` in the
  URL). A **`FakeSink`** makes the worker fully unit-testable without a database.
- **Config** in the local SQLCipher DB (`audit_offload` singleton, migration 048):
  enabled, connection fields, **password encrypted** (AES-256-GCM via
  `integrations::auth::encrypt_token`), `require_tls`, per-datatype toggles,
  high-water marks, `origin_fingerprint`, schema-ready + status.
- **`origin_fingerprint`** = the hardware fingerprint, so **multiple seats offload
  to one server** and rows never collide across machines.
- **Worker** (`run_tick`): when enabled + entitled, ensure schema once, then page
  local `audit_log`/`issues` after the high-water, INSERT to the sink, and advance
  the high-water **only on success**. Any error sets `last_error` and leaves the
  high-water put — the next tick retries with no gaps or duplicates.

## Remote schema (`trcaa_offload`) — append-only / immutable

Everything is `INSERT ... ON CONFLICT DO NOTHING`, so the customer can grant an
**INSERT-only role** (no UPDATE/DELETE) → **server-side immutability**:

- `audit_log(origin_fingerprint, id, …, prev_hash, entry_hash,
  PRIMARY KEY(origin_fingerprint, id))` — audit entries are naturally immutable;
  the chain columns carry across so integrity is verifiable on the server.
- `issues(origin_fingerprint, id, updated_at, …,
  PRIMARY KEY(origin_fingerprint, id, updated_at))` — each edit is a **new
  immutable version** (full history), not an in-place update.
- `resolution_steps` / `timeline_events` / `documents` keyed on
  `(origin_fingerprint, id)` — RCA/postmortem content lives in `documents`.

Idempotency comes from the PK + `ON CONFLICT DO NOTHING`: re-sending after an
outage is a no-op.

## Gating & safety

- Every command + the worker start gate on `guard::require(AuditOffload)`.
- The DB password is encrypted at rest; only `sslmode=require` (default) or
  stronger is used unless the user explicitly disables TLS for a trusted LAN PG.
- Turning offload off stops the worker; local data and normal operation are
  unaffected throughout.

## Verification

Customers get a SQL snippet (`docs/wiki/audit-offload.md`) that walks the
mirrored `audit_log` per `origin_fingerprint` in chain order and recomputes each
`entry_hash` (`sha256(prev_hash|id|timestamp|action|entity_type|entity_id|user_id|details)`)
to prove the chain is intact on their server.

## Testing

- Unit (FakeSink): resume from high-water, idempotent re-offload (no dup/no gap),
  outage → high-water not advanced → catch-up, chain columns preserved, gating.
- Integration (`TRCAA_TEST_PG_URL` env-gated; runs against a throwaway
  `postgres:16`): ensure_schema + real INSERT + server-side chain re-verify.
- Frontend: vitest for the settings page states.
