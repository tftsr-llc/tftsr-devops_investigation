// Copyright (c) 2025 Shaun Arman
// MIT License - see LICENSE file for details

//! Enterprise audit/history offload to a customer PostgreSQL (Phase 8,
//! `AUDIT_OFFLOAD`).
//!
//! Continuously mirrors this install's audit trail + incident history to a
//! customer-provided Postgres server, **append-only** and TLS, with the audit
//! hash chain preserved for server-side verification. See
//! `docs/plans/audit-offload-design.md`. Built in phases: 8a config + sink
//! (this), 8b worker, 8c commands + UI.

pub mod commands;
pub mod config;
pub mod pg;
pub mod sink;
pub mod worker;

pub use commands::OffloadRuntime;
pub use config::OffloadSettings;
pub use sink::{AuditRow, DocRow, IssueRow, OffloadSink};
pub use worker::{run_tick, TickOutcome};
