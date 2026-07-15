// Copyright (c) 2025 Shaun Arman
// MIT License - see LICENSE file for details

//! The offload worker: mirror new local audit/incident rows to the sink.
//!
//! [`run_tick`] pages local `audit_log`/`issues` after the stored high-water,
//! writes each batch to the sink, and advances the high-water **only on a
//! successful write**. A sink error leaves the high-water put, so the next tick
//! retries the same rows — and because the sink is idempotent, catch-up after an
//! outage produces no gaps and no duplicates. The local DB is only ever read
//! (plus the high-water bookkeeping); normal operation is never blocked.

use std::sync::Mutex;

use anyhow::{anyhow, Result};
use rusqlite::{Connection, OptionalExtension};

use super::config::{self, Hw};
use super::sink::{AuditRow, DocRow, IssueRow, OffloadSink};
use super::OffloadSettings;

const PAGE: usize = 500;

#[derive(Debug, Default, PartialEq, Eq)]
pub struct TickOutcome {
    pub audit: usize,
    pub issues: usize,
}

fn locked(db: &Mutex<Connection>) -> Result<std::sync::MutexGuard<'_, Connection>> {
    db.lock().map_err(|e| anyhow!("db mutex poisoned: {e}"))
}

/// Local `audit_log` rows after the high-water `entry_hash`, in chain order.
fn fetch_audit_after(conn: &Connection, hw: &str, limit: usize) -> Result<Vec<AuditRow>> {
    let map = |r: &rusqlite::Row<'_>| {
        Ok(AuditRow {
            id: r.get(0)?,
            timestamp: r.get(1)?,
            action: r.get(2)?,
            entity_type: r.get(3)?,
            entity_id: r.get(4)?,
            user_id: r.get(5)?,
            details: r.get(6)?,
            prev_hash: r.get(7)?,
            entry_hash: r.get(8)?,
        })
    };
    const COLS: &str =
        "id, timestamp, action, entity_type, entity_id, user_id, details, prev_hash, entry_hash";
    let anchor: Option<(String, String)> = if hw.is_empty() {
        None
    } else {
        conn.query_row(
            "SELECT timestamp, id FROM audit_log WHERE entry_hash = ?1",
            [hw],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?
    };
    let rows = match anchor {
        Some((ts, id)) => conn
            .prepare(&format!(
                "SELECT {COLS} FROM audit_log WHERE entry_hash <> '' AND (timestamp, id) > (?1, ?2) \
                 ORDER BY timestamp ASC, id ASC LIMIT ?3"
            ))?
            .query_map(rusqlite::params![ts, id, limit as i64], map)?
            .collect::<Result<_, _>>()?,
        None => conn
            .prepare(&format!(
                "SELECT {COLS} FROM audit_log WHERE entry_hash <> '' \
                 ORDER BY timestamp ASC, id ASC LIMIT ?1"
            ))?
            .query_map(rusqlite::params![limit as i64], map)?
            .collect::<Result<_, _>>()?,
    };
    Ok(rows)
}

/// Local incidents updated after the high-water `updated_at`, with their docs.
fn fetch_issues_after(conn: &Connection, hw: &str, limit: usize) -> Result<Vec<IssueRow>> {
    let mut stmt = conn.prepare(
        "SELECT id, title, description, severity, status, category, source, created_at, updated_at, \
                resolved_at, assigned_to, tags \
         FROM issues WHERE updated_at > ?1 ORDER BY updated_at ASC, id ASC LIMIT ?2",
    )?;
    let mut issues: Vec<IssueRow> = stmt
        .query_map(rusqlite::params![hw, limit as i64], |r| {
            Ok(IssueRow {
                id: r.get(0)?,
                title: r.get(1)?,
                description: r.get(2)?,
                severity: r.get(3)?,
                status: r.get(4)?,
                category: r.get(5)?,
                source: r.get(6)?,
                created_at: r.get(7)?,
                updated_at: r.get(8)?,
                resolved_at: r.get(9)?,
                assigned_to: r.get(10)?,
                tags: r.get(11)?,
                documents: Vec::new(),
            })
        })?
        .collect::<Result<_, _>>()?;
    for issue in &mut issues {
        issue.documents = conn
            .prepare(
                "SELECT id, issue_id, doc_type, title, content_md, created_at, updated_at \
                 FROM documents WHERE issue_id = ?1 ORDER BY created_at ASC",
            )?
            .query_map([&issue.id], |r| {
                Ok(DocRow {
                    id: r.get(0)?,
                    issue_id: r.get(1)?,
                    doc_type: r.get(2)?,
                    title: r.get(3)?,
                    content_md: r.get(4)?,
                    created_at: r.get(5)?,
                    updated_at: r.get(6)?,
                })
            })?
            .collect::<Result<_, _>>()?;
    }
    Ok(issues)
}

/// Run one offload pass. Records the outcome (`last_error`/`last_success_at`) and
/// returns how many rows were mirrored. Never advances a high-water past a failed
/// write, and never mutates local data beyond its own bookkeeping.
pub async fn run_tick(
    db: &Mutex<Connection>,
    sink: &dyn OffloadSink,
    settings: &OffloadSettings,
    origin: &str,
) -> Result<TickOutcome> {
    match run_tick_inner(db, sink, settings, origin).await {
        Ok(out) => {
            let c = locked(db)?;
            config::record_outcome(&c, None)?;
            Ok(out)
        }
        Err(e) => {
            if let Ok(c) = locked(db) {
                let _ = config::record_outcome(&c, Some(&e.to_string()));
            }
            Err(e)
        }
    }
}

async fn run_tick_inner(
    db: &Mutex<Connection>,
    sink: &dyn OffloadSink,
    settings: &OffloadSettings,
    origin: &str,
) -> Result<TickOutcome> {
    let mut out = TickOutcome::default();

    // Ensure the remote schema exists (once per target).
    let ready = {
        let c = locked(db)?;
        config::is_schema_ready(&c)?
    };
    if !ready {
        sink.ensure_schema(&settings.schema_name).await?;
        let c = locked(db)?;
        config::set_schema_ready(&c, true)?;
    }

    if settings.offload_audit {
        loop {
            let hw = {
                let c = locked(db)?;
                config::get_high_water(&c, Hw::Audit)?
            };
            let rows = {
                let c = locked(db)?;
                fetch_audit_after(&c, &hw, PAGE)?
            };
            if rows.is_empty() {
                break;
            }
            sink.write_audit(&settings.schema_name, origin, &rows)
                .await?;
            let new_hw = rows.last().unwrap().entry_hash.clone();
            {
                let c = locked(db)?;
                config::set_high_water(&c, Hw::Audit, &new_hw)?;
            }
            out.audit += rows.len();
            if rows.len() < PAGE {
                break;
            }
        }
    }

    if settings.offload_issues {
        loop {
            let hw = {
                let c = locked(db)?;
                config::get_high_water(&c, Hw::Issues)?
            };
            let issues = {
                let c = locked(db)?;
                fetch_issues_after(&c, &hw, PAGE)?
            };
            if issues.is_empty() {
                break;
            }
            sink.write_issues(&settings.schema_name, origin, &issues)
                .await?;
            let new_hw = issues.last().unwrap().updated_at.clone();
            {
                let c = locked(db)?;
                config::set_high_water(&c, Hw::Issues, &new_hw)?;
            }
            out.issues += issues.len();
            if issues.len() < PAGE {
                break;
            }
        }
    }

    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audit::log::write_audit_event;
    use crate::audit_offload::sink::FakeSink;
    use crate::db::migrations::run_migrations;

    fn db() -> Mutex<Connection> {
        let c = Connection::open_in_memory().unwrap();
        run_migrations(&c).unwrap();
        Mutex::new(c)
    }

    fn settings() -> OffloadSettings {
        OffloadSettings {
            enabled: true,
            host: "h".into(),
            port: 5432,
            dbname: "d".into(),
            username: "u".into(),
            password: "p".into(),
            require_tls: true,
            offload_audit: true,
            offload_issues: true,
            schema_name: "trcaa_offload".into(),
        }
    }

    fn seed_audit(db: &Mutex<Connection>, n: usize) {
        let c = db.lock().unwrap();
        for i in 0..n {
            write_audit_event(&c, &format!("act{i}"), "issue", &format!("i{i}"), "{}").unwrap();
        }
    }

    #[tokio::test]
    async fn offloads_audit_and_issues_then_resumes() {
        let db = db();
        seed_audit(&db, 3);
        {
            let c = db.lock().unwrap();
            c.execute(
                "INSERT INTO issues (id, title, updated_at) VALUES ('i1','Disk','2026-01-01 00:00:01')",
                [],
            )
            .unwrap();
            c.execute(
                "INSERT INTO documents (id, issue_id, doc_type, title, content_md, created_at, updated_at) \
                 VALUES ('d1','i1','postmortem','PM','## root cause',1,2)",
                [],
            )
            .unwrap();
        }
        let sink = FakeSink::new();
        let s = settings();

        let out = run_tick(&db, &sink, &s, "fp1").await.unwrap();
        assert_eq!(out.audit, 3);
        assert_eq!(out.issues, 1);
        assert!(sink.schema_was_ensured());
        assert_eq!(sink.audit_count(), 3);
        assert_eq!(sink.issue_count(), 1);
        // Chain columns carried through.
        assert!(sink
            .audit_rows()
            .iter()
            .all(|(_, r)| !r.entry_hash.is_empty()));

        // Idempotent re-run with no new data → nothing added.
        let out2 = run_tick(&db, &sink, &s, "fp1").await.unwrap();
        assert_eq!(
            out2,
            TickOutcome {
                audit: 0,
                issues: 0
            }
        );
        assert_eq!(sink.audit_count(), 3);

        // Resume: add more, only the delta offloads.
        seed_audit(&db, 2); // ids i0/i1 collide? no — write_audit_event uses uuid ids
        let out3 = run_tick(&db, &sink, &s, "fp1").await.unwrap();
        assert_eq!(out3.audit, 2);
        assert_eq!(sink.audit_count(), 5);
    }

    #[tokio::test]
    async fn outage_does_not_advance_high_water_and_catches_up() {
        let db = db();
        seed_audit(&db, 4);
        let sink = FakeSink::new();
        let s = settings();

        // Schema ensured on the first (successful) attempt would fail here too:
        sink.set_fail(true);
        assert!(run_tick(&db, &sink, &s, "fp1").await.is_err());
        assert_eq!(sink.audit_count(), 0);
        {
            let c = db.lock().unwrap();
            // High-water untouched, and the error was recorded.
            assert_eq!(config::get_high_water(&c, Hw::Audit).unwrap(), "");
            let err: String = c
                .query_row("SELECT last_error FROM audit_offload WHERE id=1", [], |r| {
                    r.get(0)
                })
                .unwrap();
            assert!(!err.is_empty());
        }

        // Recover → full catch-up, no gaps, no dupes.
        sink.set_fail(false);
        let out = run_tick(&db, &sink, &s, "fp1").await.unwrap();
        assert_eq!(out.audit, 4);
        assert_eq!(sink.audit_count(), 4);
    }

    #[tokio::test]
    async fn respects_datatype_toggles() {
        let db = db();
        seed_audit(&db, 2);
        {
            let c = db.lock().unwrap();
            c.execute(
                "INSERT INTO issues (id, title, updated_at) VALUES ('i1','x','2026-01-01 00:00:01')",
                [],
            )
            .unwrap();
        }
        let sink = FakeSink::new();
        let mut s = settings();
        s.offload_issues = false; // audit only

        let out = run_tick(&db, &sink, &s, "fp1").await.unwrap();
        assert_eq!(out.audit, 2);
        assert_eq!(out.issues, 0);
        assert_eq!(sink.issue_count(), 0);
    }
}
