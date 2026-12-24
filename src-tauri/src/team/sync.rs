// Copyright (c) 2025 Shaun Arman
// MIT License - see LICENSE file for details

//! Read-only pull replication of a peer's audit chain + incident history.
//!
//! Over an established [`Session`](super::transport::Session), a node **pulls**
//! from a paired peer (design §9): `HELLO`, then paged `AUDIT_SINCE` /
//! `ISSUES_SINCE` requests. Imported audit rows are verified **link-by-link**
//! with the writer's own hash function ([`crate::audit::log::compute_entry_hash_parts`])
//! before being committed to the quarantined `peer_*` tables, so tamper-evidence
//! carries across the wire — a broken chain halts the import and flags the peer,
//! it is never silently repaired. High-water marks make every pull resumable and
//! idempotent.

use std::sync::Mutex;

use anyhow::{anyhow, bail, Context, Result};
use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncRead, AsyncWrite};

use super::store::{self, datatype, status};
use super::transport::Session;

/// Rows per page. Human-paced audit/incident volume keeps this comfortable.
const PAGE: u32 = 500;

// ── Wire types ──────────────────────────────────────────────────────────

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AuditRecord {
    pub id: String,
    pub timestamp: String,
    pub action: String,
    pub entity_type: String,
    pub entity_id: String,
    pub user_id: String,
    pub details: String,
    pub prev_hash: String,
    pub entry_hash: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ResolutionStepRecord {
    pub id: String,
    pub issue_id: String,
    pub step_order: i64,
    pub why_question: String,
    pub answer: String,
    pub evidence: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TimelineEventRecord {
    pub id: String,
    pub issue_id: String,
    pub event_type: String,
    pub description: String,
    pub metadata: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DocumentRecord {
    pub id: String,
    pub issue_id: String,
    pub doc_type: String,
    pub title: String,
    pub content_md: String,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IssueRecord {
    pub id: String,
    pub title: String,
    pub description: String,
    pub severity: String,
    pub status: String,
    pub category: String,
    pub source: String,
    pub created_at: String,
    pub updated_at: String,
    pub resolved_at: Option<String>,
    pub assigned_to: String,
    pub tags: String,
    pub steps: Vec<ResolutionStepRecord>,
    pub timeline: Vec<TimelineEventRecord>,
    pub documents: Vec<DocumentRecord>,
}

#[derive(Debug, Serialize, Deserialize)]
enum Req {
    Hello {
        node_id: String,
        display_name: String,
    },
    AuditSince {
        after_hash: String,
        limit: u32,
    },
    IssuesSince {
        after_updated: String,
        limit: u32,
    },
    Bye,
}

#[derive(Debug, Serialize, Deserialize)]
enum Resp {
    Hello {
        node_id: String,
        display_name: String,
    },
    Audit {
        records: Vec<AuditRecord>,
        done: bool,
    },
    Issues {
        records: Vec<IssueRecord>,
        done: bool,
    },
    Error {
        msg: String,
    },
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct SyncOutcome {
    pub audit_imported: usize,
    pub issues_imported: usize,
    /// `Some(msg)` if a replicated audit chain failed verification (import halted).
    pub chain_error: Option<String>,
}

// ── Chain verification (the security-critical core) ─────────────────────

/// Verify a replicated audit record links to `expected_prev` and that its stored
/// `entry_hash` recomputes from its fields — using the writer's exact algorithm.
pub fn verify_and_link(rec: &AuditRecord, expected_prev: &str) -> Result<(), String> {
    if rec.prev_hash != expected_prev {
        return Err(format!(
            "chain break at {}: prev_hash {:?} != expected {:?}",
            rec.id, rec.prev_hash, expected_prev
        ));
    }
    let computed = crate::audit::log::compute_entry_hash_parts(
        &rec.prev_hash,
        &rec.id,
        &rec.timestamp,
        &rec.action,
        &rec.entity_type,
        &rec.entity_id,
        &rec.user_id,
        &rec.details,
    );
    if computed != rec.entry_hash {
        return Err(format!("tampered entry {}: hash mismatch", rec.id));
    }
    Ok(())
}

// ── Server side (answering a peer's pull) ───────────────────────────────

fn query_audit_since(
    conn: &Connection,
    after_hash: &str,
    limit: u32,
) -> Result<(Vec<AuditRecord>, bool)> {
    let anchor: Option<(String, String)> = if after_hash.is_empty() {
        None
    } else {
        conn.query_row(
            "SELECT timestamp, id FROM audit_log WHERE entry_hash = ?1",
            [after_hash],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?
    };
    let map = |r: &rusqlite::Row<'_>| {
        Ok(AuditRecord {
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
    let records: Vec<AuditRecord> = match anchor {
        Some((ts, id)) => conn
            .prepare(&format!(
                "SELECT {COLS} FROM audit_log WHERE entry_hash <> '' AND (timestamp, id) > (?1, ?2) \
                 ORDER BY timestamp ASC, id ASC LIMIT ?3"
            ))?
            .query_map(rusqlite::params![ts, id, limit], map)?
            .collect::<Result<_, _>>()?,
        None => conn
            .prepare(&format!(
                "SELECT {COLS} FROM audit_log WHERE entry_hash <> '' \
                 ORDER BY timestamp ASC, id ASC LIMIT ?1"
            ))?
            .query_map(rusqlite::params![limit], map)?
            .collect::<Result<_, _>>()?,
    };
    let done = records.len() < limit as usize;
    Ok((records, done))
}

fn query_issues_since(
    conn: &Connection,
    after_updated: &str,
    limit: u32,
) -> Result<(Vec<IssueRecord>, bool)> {
    let mut stmt = conn.prepare(
        "SELECT id, title, description, severity, status, category, source, created_at, updated_at, \
                resolved_at, assigned_to, tags \
         FROM issues WHERE updated_at > ?1 ORDER BY updated_at ASC, id ASC LIMIT ?2",
    )?;
    let mut issues: Vec<IssueRecord> = stmt
        .query_map(rusqlite::params![after_updated, limit], |r| {
            Ok(IssueRecord {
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
                steps: Vec::new(),
                timeline: Vec::new(),
                documents: Vec::new(),
            })
        })?
        .collect::<Result<_, _>>()?;

    for issue in &mut issues {
        issue.steps = conn
            .prepare(
                "SELECT id, issue_id, step_order, why_question, answer, evidence, created_at \
                 FROM resolution_steps WHERE issue_id = ?1 ORDER BY step_order ASC",
            )?
            .query_map([&issue.id], |r| {
                Ok(ResolutionStepRecord {
                    id: r.get(0)?,
                    issue_id: r.get(1)?,
                    step_order: r.get(2)?,
                    why_question: r.get(3)?,
                    answer: r.get(4)?,
                    evidence: r.get(5)?,
                    created_at: r.get(6)?,
                })
            })?
            .collect::<Result<_, _>>()?;
        issue.timeline = conn
            .prepare(
                "SELECT id, issue_id, event_type, description, metadata, created_at \
                 FROM timeline_events WHERE issue_id = ?1 ORDER BY created_at ASC",
            )?
            .query_map([&issue.id], |r| {
                Ok(TimelineEventRecord {
                    id: r.get(0)?,
                    issue_id: r.get(1)?,
                    event_type: r.get(2)?,
                    description: r.get(3)?,
                    metadata: r.get(4)?,
                    created_at: r.get(5)?,
                })
            })?
            .collect::<Result<_, _>>()?;
        issue.documents = conn
            .prepare(
                "SELECT id, issue_id, doc_type, title, content_md, created_at, updated_at \
                 FROM documents WHERE issue_id = ?1 ORDER BY created_at ASC",
            )?
            .query_map([&issue.id], |r| {
                Ok(DocumentRecord {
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
    let done = issues.len() < limit as usize;
    Ok((issues, done))
}

/// Serve pull requests from a peer until it says `Bye` or disconnects.
pub async fn serve<S>(
    mut session: Session<S>,
    db: &Mutex<Connection>,
    node_id: &str,
    display_name: &str,
) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    loop {
        let raw = match session.recv().await {
            Ok(r) => r,
            Err(_) => break, // peer disconnected
        };
        let req: Req = serde_json::from_slice(&raw).context("decode team request")?;
        if matches!(req, Req::Bye) {
            break;
        }
        let resp = {
            let conn = locked(db)?;
            match req {
                Req::Hello { .. } => Resp::Hello {
                    node_id: node_id.to_string(),
                    display_name: display_name.to_string(),
                },
                Req::AuditSince { after_hash, limit } => {
                    match query_audit_since(&conn, &after_hash, limit.min(PAGE)) {
                        Ok((records, done)) => Resp::Audit { records, done },
                        Err(e) => Resp::Error { msg: e.to_string() },
                    }
                }
                Req::IssuesSince {
                    after_updated,
                    limit,
                } => match query_issues_since(&conn, &after_updated, limit.min(PAGE)) {
                    Ok((records, done)) => Resp::Issues { records, done },
                    Err(e) => Resp::Error { msg: e.to_string() },
                },
                Req::Bye => unreachable!(),
            }
        };
        session.send(&serde_json::to_vec(&resp)?).await?;
    }
    Ok(())
}

// ── Client side (pulling from a peer) ───────────────────────────────────

fn insert_peer_audit(conn: &Connection, origin: &str, rec: &AuditRecord) -> Result<()> {
    conn.execute(
        "INSERT OR IGNORE INTO peer_audit_log \
            (origin_node_id, id, timestamp, action, entity_type, entity_id, user_id, details, prev_hash, entry_hash) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
        rusqlite::params![
            origin, rec.id, rec.timestamp, rec.action, rec.entity_type, rec.entity_id,
            rec.user_id, rec.details, rec.prev_hash, rec.entry_hash
        ],
    )?;
    Ok(())
}

fn upsert_peer_issue(conn: &Connection, origin: &str, iss: &IssueRecord) -> Result<()> {
    conn.execute(
        "INSERT OR REPLACE INTO peer_issues \
            (origin_node_id, id, title, description, severity, status, category, source, \
             created_at, updated_at, resolved_at, assigned_to, tags) \
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13)",
        rusqlite::params![
            origin,
            iss.id,
            iss.title,
            iss.description,
            iss.severity,
            iss.status,
            iss.category,
            iss.source,
            iss.created_at,
            iss.updated_at,
            iss.resolved_at,
            iss.assigned_to,
            iss.tags
        ],
    )?;
    // Children: replace the set for this issue so edits/removals propagate.
    conn.execute(
        "DELETE FROM peer_resolution_steps WHERE origin_node_id = ?1 AND issue_id = ?2",
        rusqlite::params![origin, iss.id],
    )?;
    for s in &iss.steps {
        conn.execute(
            "INSERT OR REPLACE INTO peer_resolution_steps \
                (origin_node_id, id, issue_id, step_order, why_question, answer, evidence, created_at) \
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8)",
            rusqlite::params![origin, s.id, s.issue_id, s.step_order, s.why_question, s.answer, s.evidence, s.created_at],
        )?;
    }
    conn.execute(
        "DELETE FROM peer_timeline_events WHERE origin_node_id = ?1 AND issue_id = ?2",
        rusqlite::params![origin, iss.id],
    )?;
    for t in &iss.timeline {
        conn.execute(
            "INSERT OR REPLACE INTO peer_timeline_events \
                (origin_node_id, id, issue_id, event_type, description, metadata, created_at) \
             VALUES (?1,?2,?3,?4,?5,?6,?7)",
            rusqlite::params![
                origin,
                t.id,
                t.issue_id,
                t.event_type,
                t.description,
                t.metadata,
                t.created_at
            ],
        )?;
    }
    conn.execute(
        "DELETE FROM peer_documents WHERE origin_node_id = ?1 AND issue_id = ?2",
        rusqlite::params![origin, iss.id],
    )?;
    for d in &iss.documents {
        conn.execute(
            "INSERT OR REPLACE INTO peer_documents \
                (origin_node_id, id, issue_id, doc_type, title, content_md, created_at, updated_at) \
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8)",
            rusqlite::params![origin, d.id, d.issue_id, d.doc_type, d.title, d.content_md, d.created_at, d.updated_at],
        )?;
    }
    Ok(())
}

/// Pull a peer's audit chain + incident history into the local `peer_*` tables.
pub async fn pull<S>(
    mut session: Session<S>,
    db: &Mutex<Connection>,
    origin: &str,
    my_id: &str,
    my_name: &str,
) -> Result<SyncOutcome>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let mut outcome = SyncOutcome::default();

    send(
        &mut session,
        &Req::Hello {
            node_id: my_id.into(),
            display_name: my_name.into(),
        },
    )
    .await?;
    // The peer identifies itself in its Hello; record it so status/high-water
    // writes below have a row (discovery/pairing normally create it first, but
    // this keeps pull self-sufficient without downgrading a paired peer).
    if let Resp::Hello { display_name, .. } = recv::<_, Resp>(&mut session).await? {
        let c = locked(db)?;
        store::record_seen(&c, origin, &display_name)?;
    }

    // ── Audit chain (verified) ──
    let mut expected_prev = {
        let c = locked(db)?;
        store::get_high_water(&c, origin, datatype::AUDIT)?.unwrap_or_default()
    };
    loop {
        send(
            &mut session,
            &Req::AuditSince {
                after_hash: expected_prev.clone(),
                limit: PAGE,
            },
        )
        .await?;
        let (records, done) = match recv(&mut session).await? {
            Resp::Audit { records, done } => (records, done),
            Resp::Error { msg } => bail!("peer error (audit): {msg}"),
            _ => bail!("unexpected response to AuditSince"),
        };
        {
            let c = locked(db)?;
            for rec in &records {
                if let Err(msg) = verify_and_link(rec, &expected_prev) {
                    store::set_status(&c, origin, status::CHAIN_ERROR, &msg)?;
                    store::set_high_water(&c, origin, datatype::AUDIT, &expected_prev)?;
                    outcome.chain_error = Some(msg);
                    break;
                }
                insert_peer_audit(&c, origin, rec)?;
                expected_prev = rec.entry_hash.clone();
                outcome.audit_imported += 1;
            }
            if outcome.chain_error.is_none() {
                store::set_high_water(&c, origin, datatype::AUDIT, &expected_prev)?;
            }
        }
        // Guard dropped: safe to touch the network again.
        if outcome.chain_error.is_some() {
            let _ = send(&mut session, &Req::Bye).await;
            return Ok(outcome);
        }
        if done {
            break;
        }
    }

    // ── Incident history (upsert) ──
    let mut after_updated = {
        let c = locked(db)?;
        store::get_high_water(&c, origin, datatype::ISSUES)?.unwrap_or_default()
    };
    loop {
        send(
            &mut session,
            &Req::IssuesSince {
                after_updated: after_updated.clone(),
                limit: PAGE,
            },
        )
        .await?;
        let (records, done) = match recv(&mut session).await? {
            Resp::Issues { records, done } => (records, done),
            Resp::Error { msg } => bail!("peer error (issues): {msg}"),
            _ => bail!("unexpected response to IssuesSince"),
        };
        {
            let c = locked(db)?;
            for iss in &records {
                upsert_peer_issue(&c, origin, iss)?;
                after_updated = iss.updated_at.clone();
                outcome.issues_imported += 1;
            }
            if !records.is_empty() {
                store::set_high_water(&c, origin, datatype::ISSUES, &after_updated)?;
            }
        }
        if done {
            break;
        }
    }

    {
        let c = locked(db)?;
        store::set_status(&c, origin, status::OK, "")?;
    }
    send(&mut session, &Req::Bye).await?;
    Ok(outcome)
}

fn locked(db: &Mutex<Connection>) -> Result<std::sync::MutexGuard<'_, Connection>> {
    db.lock().map_err(|e| anyhow!("db mutex poisoned: {e}"))
}

async fn send<S, T: Serialize>(session: &mut Session<S>, msg: &T) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    session.send(&serde_json::to_vec(msg)?).await
}

async fn recv<S, T: for<'de> Deserialize<'de>>(session: &mut Session<S>) -> Result<T>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let raw = session.recv().await?;
    serde_json::from_slice(&raw).context("decode team message")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audit::log::write_audit_event;
    use crate::db::migrations::run_migrations;
    use crate::team::transport::{NodeKeypair, Session};

    fn mem() -> Connection {
        let c = Connection::open_in_memory().unwrap();
        run_migrations(&c).unwrap();
        c
    }

    fn make_audit_record(prev: &str, id: &str, action: &str) -> AuditRecord {
        let (timestamp, entity_type, entity_id, user_id, details) =
            ("2026-01-01T00:00:00Z", "issue", "i1", "local", "{}");
        let entry_hash = crate::audit::log::compute_entry_hash_parts(
            prev,
            id,
            timestamp,
            action,
            entity_type,
            entity_id,
            user_id,
            details,
        );
        AuditRecord {
            id: id.into(),
            timestamp: timestamp.into(),
            action: action.into(),
            entity_type: entity_type.into(),
            entity_id: entity_id.into(),
            user_id: user_id.into(),
            details: details.into(),
            prev_hash: prev.into(),
            entry_hash,
        }
    }

    #[test]
    fn verify_accepts_good_chain_and_rejects_tampering() {
        let r1 = make_audit_record("", "a1", "create");
        let r2 = make_audit_record(&r1.entry_hash, "a2", "update");
        assert!(verify_and_link(&r1, "").is_ok());
        assert!(verify_and_link(&r2, &r1.entry_hash).is_ok());
        // Wrong expected prev (reorder/fork).
        assert!(verify_and_link(&r2, "").is_err());
        // Tampered field but stale hash.
        let mut bad = r1.clone();
        bad.action = "delete".into();
        assert!(verify_and_link(&bad, "").is_err());
    }

    async fn session_pair() -> (
        Session<tokio::io::DuplexStream>,
        Session<tokio::io::DuplexStream>,
    ) {
        let (a, b) = tokio::io::duplex(1 << 20);
        let (ka, kb) = (
            NodeKeypair::generate().unwrap(),
            NodeKeypair::generate().unwrap(),
        );
        let psk = [5u8; 32];
        let (ra, rb) = tokio::join!(
            Session::initiate(a, &psk, &ka),
            Session::respond(b, &psk, &kb)
        );
        (ra.unwrap(), rb.unwrap())
    }

    #[tokio::test]
    async fn two_node_pull_replicates_audit_and_issues() {
        // Server DB (node A) with a real hash-chained audit log + an issue.
        let server = Mutex::new(mem());
        {
            let c = server.lock().unwrap();
            write_audit_event(&c, "create_issue", "issue", "i1", "{}").unwrap();
            write_audit_event(&c, "add_step", "issue", "i1", "{}").unwrap();
            write_audit_event(&c, "resolve", "issue", "i1", "{}").unwrap();
            c.execute(
                "INSERT INTO issues (id, title, updated_at) VALUES ('i1','Disk full','2026-01-02 00:00:00')",
                [],
            )
            .unwrap();
            c.execute(
                "INSERT INTO resolution_steps (id, issue_id, step_order, why_question) \
                 VALUES ('s1','i1',0,'why full?')",
                [],
            )
            .unwrap();
        }
        let client = Mutex::new(mem());

        let (sa, sb) = session_pair().await;
        let (serve_res, pull_res) = tokio::join!(
            serve(sa, &server, "node-a", "Ada"),
            pull(sb, &client, "node-a", "node-b", "Bob"),
        );
        serve_res.unwrap();
        let outcome = pull_res.unwrap();

        assert_eq!(outcome.chain_error, None);
        assert_eq!(outcome.audit_imported, 3);
        assert_eq!(outcome.issues_imported, 1);

        let c = client.lock().unwrap();
        let n: i64 = c
            .query_row(
                "SELECT COUNT(*) FROM peer_audit_log WHERE origin_node_id='node-a'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(n, 3);
        let title: String = c
            .query_row(
                "SELECT title FROM peer_issues WHERE origin_node_id='node-a' AND id='i1'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(title, "Disk full");
        let steps: i64 = c
            .query_row(
                "SELECT COUNT(*) FROM peer_resolution_steps WHERE origin_node_id='node-a'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(steps, 1);
        // Peer marked ok.
        assert_eq!(
            store::get_peer(&c, "node-a").unwrap().unwrap().status,
            status::OK
        );
    }

    #[tokio::test]
    async fn pull_is_resumable_and_idempotent() {
        let server = Mutex::new(mem());
        {
            let c = server.lock().unwrap();
            write_audit_event(&c, "e1", "t", "1", "{}").unwrap();
        }
        let client = Mutex::new(mem());

        // First pull.
        let (sa, sb) = session_pair().await;
        let (r1, p1) = tokio::join!(
            serve(sa, &server, "a", "A"),
            pull(sb, &client, "a", "b", "B")
        );
        r1.unwrap();
        assert_eq!(p1.unwrap().audit_imported, 1);

        // Add another entry, pull again — only the new one imports.
        {
            let c = server.lock().unwrap();
            write_audit_event(&c, "e2", "t", "2", "{}").unwrap();
        }
        let (sa, sb) = session_pair().await;
        let (r2, p2) = tokio::join!(
            serve(sa, &server, "a", "A"),
            pull(sb, &client, "a", "b", "B")
        );
        r2.unwrap();
        assert_eq!(
            p2.unwrap().audit_imported,
            1,
            "resume imports only the delta"
        );

        let c = client.lock().unwrap();
        let n: i64 = c
            .query_row("SELECT COUNT(*) FROM peer_audit_log", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 2);
    }

    #[tokio::test]
    async fn tampered_peer_chain_is_detected_and_halts_import() {
        // Server chain: good genesis, then a row whose entry_hash is wrong.
        let server = Mutex::new(mem());
        {
            let c = server.lock().unwrap();
            write_audit_event(&c, "good", "t", "1", "{}").unwrap();
            let good_tip: String = c
                .query_row(
                    "SELECT entry_hash FROM audit_log ORDER BY timestamp DESC, id DESC LIMIT 1",
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            // Hand-insert a tampered row: links to good_tip but stores a bogus hash.
            c.execute(
                "INSERT INTO audit_log (id, timestamp, action, entity_type, entity_id, user_id, details, prev_hash, entry_hash) \
                 VALUES ('z2','2030-01-01T00:00:00Z','forged','t','2','local','{}',?1,'deadbeef')",
                [&good_tip],
            )
            .unwrap();
        }
        let client = Mutex::new(mem());

        let (sa, sb) = session_pair().await;
        let (rs, rp) = tokio::join!(
            serve(sa, &server, "a", "A"),
            pull(sb, &client, "a", "b", "B")
        );
        rs.unwrap();
        let outcome = rp.unwrap();

        assert!(
            outcome.chain_error.is_some(),
            "tampered entry must be caught"
        );
        assert_eq!(outcome.audit_imported, 1, "only the good prefix imports");

        let c = client.lock().unwrap();
        let n: i64 = c
            .query_row("SELECT COUNT(*) FROM peer_audit_log", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 1);
        assert_eq!(
            store::get_peer(&c, "a").unwrap().unwrap().status,
            status::CHAIN_ERROR
        );
    }
}
