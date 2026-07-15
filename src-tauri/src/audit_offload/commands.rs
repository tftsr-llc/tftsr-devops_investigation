// Copyright (c) 2025 Shaun Arman
// MIT License - see LICENSE file for details

//! Tauri command surface for audit offload (Phase 8). Every command is gated on
//! [`Entitlement::AuditOffload`]. A background loop ticks [`run_tick`] against the
//! customer PostgreSQL while offload is enabled.

use std::sync::Mutex;
use std::time::Duration;

use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use tauri::State;
use tokio::sync::Mutex as TokioMutex;

use crate::licensing::guard::{self, Entitlement};
use crate::state::AppState;

use super::config::{self, OffloadSettings};
use super::pg::PgSink;
use super::worker::run_tick;

/// How often the background worker attempts an offload pass.
const TICK_INTERVAL: Duration = Duration::from_secs(30);

/// Process-lifetime offload runtime held in [`AppState`].
#[derive(Default)]
pub struct OffloadRuntime {
    task: TokioMutex<Option<tokio::task::JoinHandle<()>>>,
}

impl OffloadRuntime {
    pub fn new() -> Self {
        Self::default()
    }
}

#[derive(Serialize)]
pub struct OffloadStatus {
    pub entitled: bool,
    pub enabled: bool,
    pub configured: bool,
    pub running: bool,
    pub target: String,
    pub require_tls: bool,
    pub offload_audit: bool,
    pub offload_issues: bool,
    pub schema_name: String,
    pub host: String,
    pub port: u16,
    pub dbname: String,
    pub username: String,
    pub last_error: String,
    pub last_success_at: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OffloadConfigInput {
    pub host: String,
    pub port: u16,
    pub dbname: String,
    pub username: String,
    /// Empty means "keep the currently-saved password".
    pub password: String,
    pub require_tls: bool,
    pub offload_audit: bool,
    pub offload_issues: bool,
    pub schema_name: String,
}

fn lock(db: &Mutex<Connection>) -> Result<std::sync::MutexGuard<'_, Connection>, String> {
    db.lock().map_err(|e| e.to_string())
}

/// Build runtime settings from user input, reusing the saved password when the
/// input leaves it blank (so editing config doesn't require re-typing it).
fn resolve_settings(
    state: &AppState,
    input: OffloadConfigInput,
    enabled: bool,
) -> Result<OffloadSettings, String> {
    let password = if input.password.is_empty() {
        let c = lock(&state.db)?;
        config::load(&c)
            .map_err(|e| e.to_string())?
            .map(|s| s.password)
            .unwrap_or_default()
    } else {
        input.password
    };
    let schema = if input.schema_name.trim().is_empty() {
        "trcaa_offload".to_string()
    } else {
        input.schema_name.trim().to_string()
    };
    Ok(OffloadSettings {
        enabled,
        host: input.host.trim().to_string(),
        port: input.port,
        dbname: input.dbname.trim().to_string(),
        username: input.username.trim().to_string(),
        password,
        require_tls: input.require_tls,
        offload_audit: input.offload_audit,
        offload_issues: input.offload_issues,
        schema_name: schema,
    })
}

fn ensure_origin(state: &AppState) -> Result<String, String> {
    let c = lock(&state.db)?;
    let fp = config::get_origin_fingerprint(&c).map_err(|e| e.to_string())?;
    if !fp.is_empty() {
        return Ok(fp);
    }
    drop(c);
    let fp = crate::licensing::fingerprint::hardware_fingerprint().map_err(|e| e.to_string())?;
    let c = lock(&state.db)?;
    config::set_origin_fingerprint(&c, &fp).map_err(|e| e.to_string())?;
    Ok(fp)
}

async fn stop_loop(state: &AppState) {
    if let Some(handle) = state.offload.task.lock().await.take() {
        handle.abort();
    }
}

async fn start_loop(state: &AppState) -> Result<(), String> {
    let origin = ensure_origin(state)?;
    let db = state.db.clone();
    let mut guard = state.offload.task.lock().await;
    // Restart to pick up the latest saved config.
    if let Some(h) = guard.take() {
        h.abort();
    }
    let handle = tokio::spawn(async move {
        loop {
            let settings = {
                match db.lock() {
                    Ok(c) => config::load(&c).ok().flatten(),
                    Err(_) => None,
                }
            };
            let Some(s) = settings else { break };
            if !s.enabled || !s.is_configured() {
                break;
            }
            match PgSink::connect(&s).await {
                Ok(sink) => {
                    let _ = run_tick(&db, &sink, &s, &origin).await;
                }
                Err(e) => {
                    if let Ok(c) = db.lock() {
                        let _ = config::record_outcome(&c, Some(&format!("connect failed: {e}")));
                    }
                }
            }
            tokio::time::sleep(TICK_INTERVAL).await;
        }
    });
    *guard = Some(handle);
    Ok(())
}

// ── Commands ────────────────────────────────────────────────────────────

#[tauri::command]
pub async fn offload_status(state: State<'_, AppState>) -> Result<OffloadStatus, String> {
    let entitled = guard::require(&state, Entitlement::AuditOffload).is_ok();
    let running = state.offload.task.lock().await.is_some();
    let settings = {
        let c = lock(&state.db)?;
        config::load(&c).map_err(|e| e.to_string())?
    };
    let (last_error, last_success_at) = {
        let c = lock(&state.db)?;
        c.query_row(
            "SELECT last_error, last_success_at FROM audit_offload WHERE id=1",
            [],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
        )
        .unwrap_or_default()
    };
    let s = settings.unwrap_or(OffloadSettings {
        enabled: false,
        host: String::new(),
        port: 5432,
        dbname: String::new(),
        username: String::new(),
        password: String::new(),
        require_tls: true,
        offload_audit: true,
        offload_issues: true,
        schema_name: "trcaa_offload".into(),
    });
    Ok(OffloadStatus {
        entitled,
        enabled: s.enabled,
        configured: s.is_configured(),
        running,
        target: s.redacted_target(),
        require_tls: s.require_tls,
        offload_audit: s.offload_audit,
        offload_issues: s.offload_issues,
        schema_name: s.schema_name,
        host: s.host,
        port: s.port,
        dbname: s.dbname,
        username: s.username,
        last_error,
        last_success_at,
    })
}

#[tauri::command]
pub async fn offload_save_config(
    state: State<'_, AppState>,
    config: OffloadConfigInput,
) -> Result<(), String> {
    guard::require(&state, Entitlement::AuditOffload)?;
    let current_enabled = {
        let c = lock(&state.db)?;
        config::load(&c)
            .map_err(|e| e.to_string())?
            .map(|s| s.enabled)
            .unwrap_or(false)
    };
    let settings = resolve_settings(&state, config, current_enabled)?;
    {
        let c = lock(&state.db)?;
        config::save(&c, &settings).map_err(|e| e.to_string())?;
    }
    // Restart the loop so a running offload picks up the new target/schema.
    if current_enabled {
        start_loop(&state).await?;
    }
    Ok(())
}

/// Validate a (possibly unsaved) config by connecting, pinging, and ensuring the
/// schema — this proves connectivity, TLS, auth, and write permission.
#[tauri::command]
pub async fn offload_test_connection(
    state: State<'_, AppState>,
    config: OffloadConfigInput,
) -> Result<(), String> {
    guard::require(&state, Entitlement::AuditOffload)?;
    let settings = resolve_settings(&state, config, false)?;
    if !settings.is_configured() {
        return Err("host, database, and username are required".into());
    }
    let sink = PgSink::connect(&settings)
        .await
        .map_err(|e| e.to_string())?;
    use super::sink::OffloadSink;
    sink.ping().await.map_err(|e| e.to_string())?;
    sink.ensure_schema(&settings.schema_name)
        .await
        .map_err(|e| e.to_string())?;
    Ok(())
}

#[tauri::command]
pub async fn offload_set_enabled(state: State<'_, AppState>, enabled: bool) -> Result<(), String> {
    guard::require(&state, Entitlement::AuditOffload)?;
    {
        let c = lock(&state.db)?;
        config::set_enabled(&c, enabled).map_err(|e| e.to_string())?;
    }
    let node = ensure_origin(&state).unwrap_or_default();
    if enabled {
        start_loop(&state).await?;
        audit(&state, "audit_offload_enabled", &node);
    } else {
        stop_loop(&state).await;
        audit(&state, "audit_offload_disabled", &node);
    }
    Ok(())
}

fn audit(state: &AppState, action: &str, origin: &str) {
    if let Ok(db) = state.db.lock() {
        let _ = crate::audit::log::write_audit_event(&db, action, "audit_offload", origin, "{}");
    }
}

/// Resume the offload loop at startup if it was enabled and the node is entitled.
pub async fn resume_if_enabled(state: &AppState) {
    if guard::require(state, Entitlement::AuditOffload).is_err() {
        return;
    }
    let enabled = state
        .db
        .lock()
        .ok()
        .and_then(|c| config::load(&c).ok().flatten())
        .map(|s| s.enabled && s.is_configured())
        .unwrap_or(false);
    if enabled {
        if let Err(e) = start_loop(state).await {
            tracing::warn!("audit offload failed to resume at startup: {e}");
        }
    }
}
