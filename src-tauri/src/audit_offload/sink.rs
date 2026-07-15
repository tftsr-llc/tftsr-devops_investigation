// Copyright (c) 2025 Shaun Arman
// MIT License - see LICENSE file for details

//! The offload sink abstraction: where mirrored audit/incident rows are written.
//!
//! [`OffloadSink`] is implemented for real customer PostgreSQL ([`super::pg::PgSink`])
//! and for an in-memory [`FakeSink`] that makes the offload worker fully
//! unit-testable without a database. All writes are append-only and idempotent
//! (the PK + `ON CONFLICT DO NOTHING` on the real sink; a keyed set on the fake).

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

use anyhow::{bail, Result};
use async_trait::async_trait;

/// One immutable audit-log entry to mirror (chain columns carried through).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuditRow {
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

/// An RCA/postmortem/document attached to an incident.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocRow {
    pub id: String,
    pub issue_id: String,
    pub doc_type: String,
    pub title: String,
    pub content_md: String,
    pub created_at: i64,
    pub updated_at: i64,
}

/// One immutable *version* of an incident (keyed on id + updated_at server-side),
/// with its RCA/postmortem documents.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IssueRow {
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
    pub documents: Vec<DocRow>,
}

/// A destination for mirrored audit/incident data.
#[async_trait]
pub trait OffloadSink: Send + Sync {
    /// Verify connectivity (and, implicitly, auth/TLS).
    async fn ping(&self) -> Result<()>;
    /// Create the `schema` and its tables if absent (idempotent).
    async fn ensure_schema(&self, schema: &str) -> Result<()>;
    /// Append audit rows for `origin` (idempotent on the primary key).
    async fn write_audit(&self, schema: &str, origin: &str, rows: &[AuditRow]) -> Result<()>;
    /// Append incident versions + their documents for `origin` (idempotent).
    async fn write_issues(&self, schema: &str, origin: &str, issues: &[IssueRow]) -> Result<()>;
}

/// Reject anything but a plain SQL identifier — schema names are interpolated
/// into DDL/DML (can't be a bind parameter), so this guards against injection.
pub fn valid_schema_ident(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 63
        && s.chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

// ── In-memory fake for tests ────────────────────────────────────────────

/// Records what would be written; mimics the real sink's idempotency (a keyed
/// set) and can simulate an outage via [`set_fail`](FakeSink::set_fail).
#[derive(Default)]
pub struct FakeSink {
    fail: AtomicBool,
    schema_ready: AtomicBool,
    audit: Mutex<Vec<(String, AuditRow)>>,
    audit_keys: Mutex<HashSet<(String, String)>>,
    issues: Mutex<Vec<(String, IssueRow)>>,
    issue_keys: Mutex<HashSet<(String, String, String)>>,
}

impl FakeSink {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn set_fail(&self, fail: bool) {
        self.fail.store(fail, Ordering::SeqCst);
    }
    pub fn schema_was_ensured(&self) -> bool {
        self.schema_ready.load(Ordering::SeqCst)
    }
    pub fn audit_count(&self) -> usize {
        self.audit.lock().unwrap().len()
    }
    pub fn issue_count(&self) -> usize {
        self.issues.lock().unwrap().len()
    }
    pub fn audit_rows(&self) -> Vec<(String, AuditRow)> {
        self.audit.lock().unwrap().clone()
    }
}

#[async_trait]
impl OffloadSink for FakeSink {
    async fn ping(&self) -> Result<()> {
        if self.fail.load(Ordering::SeqCst) {
            bail!("fake sink: simulated outage");
        }
        Ok(())
    }
    async fn ensure_schema(&self, _schema: &str) -> Result<()> {
        if self.fail.load(Ordering::SeqCst) {
            bail!("fake sink: simulated outage");
        }
        self.schema_ready.store(true, Ordering::SeqCst);
        Ok(())
    }
    async fn write_audit(&self, _schema: &str, origin: &str, rows: &[AuditRow]) -> Result<()> {
        if self.fail.load(Ordering::SeqCst) {
            bail!("fake sink: simulated outage");
        }
        let mut keys = self.audit_keys.lock().unwrap();
        let mut store = self.audit.lock().unwrap();
        for r in rows {
            if keys.insert((origin.to_string(), r.id.clone())) {
                store.push((origin.to_string(), r.clone()));
            }
        }
        Ok(())
    }
    async fn write_issues(&self, _schema: &str, origin: &str, issues: &[IssueRow]) -> Result<()> {
        if self.fail.load(Ordering::SeqCst) {
            bail!("fake sink: simulated outage");
        }
        let mut keys = self.issue_keys.lock().unwrap();
        let mut store = self.issues.lock().unwrap();
        for i in issues {
            if keys.insert((origin.to_string(), i.id.clone(), i.updated_at.clone())) {
                store.push((origin.to_string(), i.clone()));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn audit(id: &str) -> AuditRow {
        AuditRow {
            id: id.into(),
            timestamp: "t".into(),
            action: "a".into(),
            entity_type: "e".into(),
            entity_id: "1".into(),
            user_id: "u".into(),
            details: "{}".into(),
            prev_hash: "".into(),
            entry_hash: "h".into(),
        }
    }

    #[test]
    fn schema_ident_validation() {
        assert!(valid_schema_ident("trcaa_offload"));
        assert!(valid_schema_ident("_x1"));
        assert!(!valid_schema_ident(""));
        assert!(!valid_schema_ident("1bad"));
        assert!(!valid_schema_ident("drop;table"));
        assert!(!valid_schema_ident("has space"));
        assert!(!valid_schema_ident("a\"b"));
    }

    #[tokio::test]
    async fn fake_sink_is_idempotent_and_can_fail() {
        let s = FakeSink::new();
        s.ensure_schema("trcaa_offload").await.unwrap();
        assert!(s.schema_was_ensured());
        s.write_audit("x", "fp1", &[audit("a1"), audit("a2")])
            .await
            .unwrap();
        // Re-writing the same ids is a no-op (idempotent).
        s.write_audit("x", "fp1", &[audit("a1"), audit("a2"), audit("a3")])
            .await
            .unwrap();
        assert_eq!(s.audit_count(), 3);
        // Different origin does not collide.
        s.write_audit("x", "fp2", &[audit("a1")]).await.unwrap();
        assert_eq!(s.audit_count(), 4);
        // Outage.
        s.set_fail(true);
        assert!(s.write_audit("x", "fp1", &[audit("a4")]).await.is_err());
        assert_eq!(s.audit_count(), 4);
    }
}
