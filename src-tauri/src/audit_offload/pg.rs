// Copyright (c) 2025 Shaun Arman
// MIT License - see LICENSE file for details

//! Real customer-PostgreSQL sink via `sqlx` (TLS through `sslmode`).
//!
//! All writes are `INSERT ... ON CONFLICT DO NOTHING` so a customer can grant an
//! **INSERT-only** role (no UPDATE/DELETE) and get server-side immutability.
//! Audit entries are keyed `(origin_fingerprint, id)`; incident and document
//! *versions* are keyed with `updated_at`, so each edit is a new immutable row.

use std::time::Duration;

use anyhow::{bail, Result};
use async_trait::async_trait;
use sqlx::postgres::{PgConnectOptions, PgPool, PgPoolOptions, PgSslMode};
use sqlx::Executor;

use super::config::OffloadSettings;
use super::sink::{valid_schema_ident, AuditRow, IssueRow, OffloadSink};

pub struct PgSink {
    pool: PgPool,
}

impl PgSink {
    /// Connect (with a short timeout so a bad target can't stall the worker).
    pub async fn connect(s: &OffloadSettings) -> Result<Self> {
        let opts = PgConnectOptions::new()
            .host(&s.host)
            .port(s.port)
            .database(&s.dbname)
            .username(&s.username)
            .password(&s.password)
            .ssl_mode(if s.require_tls {
                PgSslMode::Require
            } else {
                PgSslMode::Disable
            });
        let pool = PgPoolOptions::new()
            .max_connections(2)
            .acquire_timeout(Duration::from_secs(10))
            .connect_with(opts)
            .await?;
        Ok(Self { pool })
    }

    /// Connect from a full `postgres://…` URL (used by the env-gated integration
    /// test; TLS is controlled by the URL's `sslmode`).
    pub async fn connect_url(url: &str) -> Result<Self> {
        let pool = PgPoolOptions::new()
            .max_connections(2)
            .acquire_timeout(Duration::from_secs(10))
            .connect(url)
            .await?;
        Ok(Self { pool })
    }
}

/// DDL for the offload schema. `schema` must already be validated.
pub fn schema_ddl(schema: &str) -> String {
    format!(
        "CREATE SCHEMA IF NOT EXISTS {schema};
         CREATE TABLE IF NOT EXISTS {schema}.audit_log (
            origin_fingerprint text NOT NULL,
            id text NOT NULL,
            timestamp text NOT NULL,
            action text NOT NULL,
            entity_type text NOT NULL,
            entity_id text NOT NULL,
            user_id text NOT NULL,
            details text NOT NULL,
            prev_hash text NOT NULL,
            entry_hash text NOT NULL,
            offloaded_at timestamptz NOT NULL DEFAULT now(),
            PRIMARY KEY (origin_fingerprint, id)
         );
         CREATE TABLE IF NOT EXISTS {schema}.issues (
            origin_fingerprint text NOT NULL,
            id text NOT NULL,
            updated_at text NOT NULL,
            title text NOT NULL DEFAULT '',
            description text NOT NULL DEFAULT '',
            severity text NOT NULL DEFAULT '',
            status text NOT NULL DEFAULT '',
            category text NOT NULL DEFAULT '',
            source text NOT NULL DEFAULT '',
            created_at text NOT NULL DEFAULT '',
            resolved_at text,
            assigned_to text NOT NULL DEFAULT '',
            tags text NOT NULL DEFAULT '',
            offloaded_at timestamptz NOT NULL DEFAULT now(),
            PRIMARY KEY (origin_fingerprint, id, updated_at)
         );
         CREATE TABLE IF NOT EXISTS {schema}.documents (
            origin_fingerprint text NOT NULL,
            id text NOT NULL,
            updated_at bigint NOT NULL,
            issue_id text NOT NULL DEFAULT '',
            doc_type text NOT NULL DEFAULT '',
            title text NOT NULL DEFAULT '',
            content_md text NOT NULL DEFAULT '',
            created_at bigint NOT NULL DEFAULT 0,
            offloaded_at timestamptz NOT NULL DEFAULT now(),
            PRIMARY KEY (origin_fingerprint, id, updated_at)
         );"
    )
}

#[async_trait]
impl OffloadSink for PgSink {
    async fn ping(&self) -> Result<()> {
        sqlx::query("SELECT 1").execute(&self.pool).await?;
        Ok(())
    }

    async fn ensure_schema(&self, schema: &str) -> Result<()> {
        if !valid_schema_ident(schema) {
            bail!("invalid offload schema name: {schema:?}");
        }
        for stmt in schema_ddl(schema)
            .split(';')
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            self.pool.execute(stmt).await?;
        }
        Ok(())
    }

    async fn write_audit(&self, schema: &str, origin: &str, rows: &[AuditRow]) -> Result<()> {
        if !valid_schema_ident(schema) {
            bail!("invalid offload schema name: {schema:?}");
        }
        let sql = format!(
            "INSERT INTO {schema}.audit_log \
                (origin_fingerprint, id, timestamp, action, entity_type, entity_id, user_id, details, prev_hash, entry_hash) \
             VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10) ON CONFLICT DO NOTHING"
        );
        let mut tx = self.pool.begin().await?;
        for r in rows {
            sqlx::query(&sql)
                .bind(origin)
                .bind(&r.id)
                .bind(&r.timestamp)
                .bind(&r.action)
                .bind(&r.entity_type)
                .bind(&r.entity_id)
                .bind(&r.user_id)
                .bind(&r.details)
                .bind(&r.prev_hash)
                .bind(&r.entry_hash)
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    async fn write_issues(&self, schema: &str, origin: &str, issues: &[IssueRow]) -> Result<()> {
        if !valid_schema_ident(schema) {
            bail!("invalid offload schema name: {schema:?}");
        }
        let issue_sql = format!(
            "INSERT INTO {schema}.issues \
                (origin_fingerprint, id, updated_at, title, description, severity, status, category, source, created_at, resolved_at, assigned_to, tags) \
             VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13) ON CONFLICT DO NOTHING"
        );
        let doc_sql = format!(
            "INSERT INTO {schema}.documents \
                (origin_fingerprint, id, updated_at, issue_id, doc_type, title, content_md, created_at) \
             VALUES ($1,$2,$3,$4,$5,$6,$7,$8) ON CONFLICT DO NOTHING"
        );
        let mut tx = self.pool.begin().await?;
        for i in issues {
            sqlx::query(&issue_sql)
                .bind(origin)
                .bind(&i.id)
                .bind(&i.updated_at)
                .bind(&i.title)
                .bind(&i.description)
                .bind(&i.severity)
                .bind(&i.status)
                .bind(&i.category)
                .bind(&i.source)
                .bind(&i.created_at)
                .bind(&i.resolved_at)
                .bind(&i.assigned_to)
                .bind(&i.tags)
                .execute(&mut *tx)
                .await?;
            for d in &i.documents {
                sqlx::query(&doc_sql)
                    .bind(origin)
                    .bind(&d.id)
                    .bind(d.updated_at)
                    .bind(&d.issue_id)
                    .bind(&d.doc_type)
                    .bind(&d.title)
                    .bind(&d.content_md)
                    .bind(d.created_at)
                    .execute(&mut *tx)
                    .await?;
            }
        }
        tx.commit().await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ddl_mentions_all_tables_and_pks() {
        let ddl = schema_ddl("trcaa_offload");
        assert!(ddl.contains("CREATE SCHEMA IF NOT EXISTS trcaa_offload"));
        assert!(ddl.contains("trcaa_offload.audit_log"));
        assert!(ddl.contains("trcaa_offload.issues"));
        assert!(ddl.contains("trcaa_offload.documents"));
        assert!(ddl.contains("PRIMARY KEY (origin_fingerprint, id)"));
        assert!(ddl.contains("PRIMARY KEY (origin_fingerprint, id, updated_at)"));
        // Chain columns carry through for server-side verification.
        assert!(ddl.contains("prev_hash") && ddl.contains("entry_hash"));
    }

    /// Real-Postgres round trip. Runs only when `TRCAA_TEST_PG_URL` is set (e.g.
    /// against a throwaway `docker run --rm -e POSTGRES_PASSWORD=pw -p 5432:5432 postgres:16`
    /// with `TRCAA_TEST_PG_URL=postgres://postgres:pw@localhost:5432/postgres?sslmode=disable`).
    /// Skipped otherwise so the suite needs no database.
    #[tokio::test]
    async fn real_pg_round_trip_is_idempotent() {
        let Ok(url) = std::env::var("TRCAA_TEST_PG_URL") else {
            eprintln!("skipping real_pg_round_trip_is_idempotent: set TRCAA_TEST_PG_URL");
            return;
        };
        let schema = "trcaa_offload_it";
        let sink = PgSink::connect_url(&url).await.expect("connect");
        sink.ping().await.expect("ping");
        sink.ensure_schema(schema).await.expect("ensure_schema");
        // Fresh start for a deterministic count.
        sqlx::query(&format!(
            "DELETE FROM {schema}.audit_log WHERE origin_fingerprint = 'it-fp'"
        ))
        .execute(&sink.pool)
        .await
        .unwrap();

        let rows = vec![
            AuditRow {
                id: "it1".into(),
                timestamp: "t1".into(),
                action: "create".into(),
                entity_type: "issue".into(),
                entity_id: "1".into(),
                user_id: "local".into(),
                details: "{}".into(),
                prev_hash: "".into(),
                entry_hash: "h1".into(),
            },
            AuditRow {
                id: "it2".into(),
                timestamp: "t2".into(),
                action: "resolve".into(),
                entity_type: "issue".into(),
                entity_id: "1".into(),
                user_id: "local".into(),
                details: "{}".into(),
                prev_hash: "h1".into(),
                entry_hash: "h2".into(),
            },
        ];
        sink.write_audit(schema, "it-fp", &rows).await.unwrap();
        // Re-writing the same rows must not error (ON CONFLICT DO NOTHING) or dup.
        sink.write_audit(schema, "it-fp", &rows).await.unwrap();

        let n: i64 = sqlx::query_scalar(&format!(
            "SELECT count(*) FROM {schema}.audit_log WHERE origin_fingerprint = 'it-fp'"
        ))
        .fetch_one(&sink.pool)
        .await
        .unwrap();
        assert_eq!(n, 2, "idempotent: two rows, no duplicates");
    }
}
