# Enterprise Audit Offload to PostgreSQL

*Enterprise tier — `AUDIT_OFFLOAD`*

TRCAA can continuously mirror this install's **audit trail and incident history**
to a **PostgreSQL server you control** — your infrastructure, your retention and
compliance policy. The offload is **append-only** and over **TLS**, and the audit
**hash chain is preserved** so you can verify integrity on your own server.

Local operation is never affected: offload is a best-effort background mirror.
If the database is unreachable, TRCAA keeps working and catches up when it
reconnects — with no gaps and no duplicates.

## What is written

Into a dedicated schema (default `trcaa_offload`), keyed by an
`origin_fingerprint` so multiple seats can safely offload to one server:

- **`audit_log`** — every audit entry with its `prev_hash` / `entry_hash` chain
  columns (immutable; `PRIMARY KEY (origin_fingerprint, id)`).
- **`issues`** — each incident, stored as an immutable **version** per edit
  (`PRIMARY KEY (origin_fingerprint, id, updated_at)`).
- **`documents`** — RCA / postmortem markdown, versioned the same way.

All inserts are `INSERT ... ON CONFLICT DO NOTHING`, so nothing is ever updated
or deleted server-side — the mirror is immutable by construction.

## Setup (customer DBA)

1. **Create a database (or reuse one) and a least-privilege role.** Because TRCAA
   only ever inserts, grant an **INSERT-only** role — no UPDATE/DELETE — for true
   server-side immutability:

   ```sql
   CREATE ROLE trcaa_writer LOGIN PASSWORD '••••••';
   CREATE SCHEMA IF NOT EXISTS trcaa_offload AUTHORIZATION trcaa_writer;
   -- TRCAA creates its tables on first connect (it owns the schema). If you
   -- prefer to pre-create them, grant only INSERT afterwards:
   --   GRANT USAGE ON SCHEMA trcaa_offload TO trcaa_writer;
   --   GRANT INSERT ON ALL TABLES IN SCHEMA trcaa_offload TO trcaa_writer;
   --   ALTER DEFAULT PRIVILEGES IN SCHEMA trcaa_offload GRANT INSERT ON TABLES TO trcaa_writer;
   ```

2. **Require TLS** on the server (`ssl = on`; ideally `hostssl` in `pg_hba.conf`).
   TRCAA connects with `sslmode=require` by default.

3. In TRCAA: **Settings → Audit Offload** (Enterprise). Enter host, port,
   database, schema, username, password; keep **Require TLS** on. Click **Test
   connection** (this also creates the schema/tables), then **Save**, then
   **Enable**.

## Verifying chain integrity on your server

The audit chain travels intact, so you can prove on your own database that no
entry was altered or dropped. This walks each origin's chain in order and
recomputes every `entry_hash` (`sha256(prev_hash|id|timestamp|action|entity_type|entity_id|user_id|details)`).
Requires PostgreSQL 14+ (for `sha256(bytea)`):

```sql
-- Any row where ok = false is tampered; the first row per origin must have prev_hash = ''.
SELECT
  origin_fingerprint,
  id,
  entry_hash,
  encode(
    sha256(convert_to(
      prev_hash || '|' || id || '|' || "timestamp" || '|' || action || '|' ||
      entity_type || '|' || entity_id || '|' || user_id || '|' || details, 'UTF8')),
    'hex') AS recomputed,
  encode(
    sha256(convert_to(
      prev_hash || '|' || id || '|' || "timestamp" || '|' || action || '|' ||
      entity_type || '|' || entity_id || '|' || user_id || '|' || details, 'UTF8')),
    'hex') = entry_hash AS ok
FROM trcaa_offload.audit_log
ORDER BY origin_fingerprint, "timestamp", id;
```

To also confirm **linkage** (each entry points at the previous entry's hash):

```sql
WITH ordered AS (
  SELECT origin_fingerprint, id, "timestamp", prev_hash, entry_hash,
         lag(entry_hash) OVER (PARTITION BY origin_fingerprint ORDER BY "timestamp", id) AS expected_prev
  FROM trcaa_offload.audit_log
)
SELECT * FROM ordered
WHERE prev_hash <> COALESCE(expected_prev, '');   -- rows here indicate a broken/forked chain
```

## Notes & limits

- Offload is **one-way** (write-only mirror) — TRCAA never reads back from your
  server.
- The DB password is stored **encrypted at rest** in TRCAA's local encrypted
  database.
- Turning offload off stops the worker immediately; your mirrored data remains on
  your server untouched.
- `resolution_steps` and `timeline_events` are not mirrored in this version
  (audit trail + incidents + RCA/postmortem documents are).
