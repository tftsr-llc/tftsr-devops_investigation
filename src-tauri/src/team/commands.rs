// Copyright (c) 2025 Shaun Arman
// MIT License - see LICENSE file for details

//! Tauri command surface for the team subsystem (design §12).
//!
//! Every command is gated on [`Entitlement::TeamAudit`]. Enabling sharing,
//! pairing, and starting/stopping the service each write a local `audit_log`
//! event. Peer data is served **read-only** from the quarantined `peer_*`
//! tables.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use rusqlite::{Connection, OptionalExtension};
use serde::Serialize;
use tauri::State;
use tokio::sync::Mutex as TokioMutex;

use crate::audit::log::write_audit_event;
use crate::licensing::guard::{self, Entitlement};
use crate::state::AppState;

use super::discovery::{DiscoveredPeer, MdnsDiscovery};
use super::service::{dial_probe, DiscoveredMap, TeamService};
use super::store::{self, NodeIdentity, PeerNode};
use super::sync::{self, AuditRecord};
use super::TeamIdentity;

/// Process-lifetime team runtime held in [`AppState`].
pub struct TeamRuntime {
    service: TokioMutex<Option<TeamService>>,
    discovered: DiscoveredMap,
}

impl Default for TeamRuntime {
    fn default() -> Self {
        Self {
            service: TokioMutex::new(None),
            discovered: Arc::new(Mutex::new(HashMap::new())),
        }
    }
}

impl TeamRuntime {
    pub fn new() -> Self {
        Self::default()
    }
}

// ── Views ───────────────────────────────────────────────────────────────

#[derive(Serialize)]
pub struct TeamStatus {
    pub entitled: bool,
    pub enabled: bool,
    pub running: bool,
    pub node_id: String,
    pub display_name: String,
    pub fingerprint: String,
}

#[derive(Serialize)]
pub struct PeerView {
    pub node_id: String,
    pub display_name: String,
    pub fingerprint: String,
    pub paired: bool,
    pub status: String,
    pub last_error: String,
    pub online: bool,
}

#[derive(Serialize)]
pub struct ChainReport {
    pub ok: bool,
    pub verified: usize,
    pub error: Option<String>,
}

// ── Helpers (no Tauri State — unit-testable) ────────────────────────────

fn merge_peer_views(
    peers: Vec<PeerNode>,
    online: &HashMap<String, DiscoveredPeer>,
) -> Vec<PeerView> {
    peers
        .into_iter()
        .map(|p| PeerView {
            online: online.contains_key(&p.node_id),
            fingerprint: p.static_pubkey.clone(),
            node_id: p.node_id,
            display_name: p.display_name,
            paired: p.paired,
            status: p.status,
            last_error: p.last_error,
        })
        .collect()
}

/// Re-verify a stored peer audit chain end-to-end (the "verify" button). Walks
/// the quarantined rows in chain order, recomputing every hash.
pub fn verify_stored_chain(conn: &Connection, origin: &str) -> Result<ChainReport, String> {
    let mut stmt = conn
        .prepare(
            "SELECT id, timestamp, action, entity_type, entity_id, user_id, details, prev_hash, entry_hash \
             FROM peer_audit_log WHERE origin_node_id = ?1 ORDER BY timestamp ASC, id ASC",
        )
        .map_err(|e| e.to_string())?;
    let rows: Vec<AuditRecord> = stmt
        .query_map([origin], |r| {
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
        })
        .map_err(|e| e.to_string())?
        .collect::<Result<_, _>>()
        .map_err(|e| e.to_string())?;

    let mut expected = String::new();
    let mut verified = 0;
    for rec in &rows {
        if let Err(e) = sync::verify_and_link(rec, &expected) {
            return Ok(ChainReport {
                ok: false,
                verified,
                error: Some(e),
            });
        }
        expected = rec.entry_hash.clone();
        verified += 1;
    }
    Ok(ChainReport {
        ok: true,
        verified,
        error: None,
    })
}

fn raw_license_key(state: &AppState) -> Result<String, String> {
    let enc: Option<String> = {
        let db = state.db.lock().map_err(|e| e.to_string())?;
        db.query_row(
            "SELECT license_key_encrypted FROM licensing WHERE id = 1",
            [],
            |r| r.get::<_, Option<String>>(0),
        )
        .optional()
        .map_err(|e| e.to_string())?
        .flatten()
    };
    let enc =
        enc.ok_or_else(|| "team sharing needs a Team license active in online mode".to_string())?;
    crate::integrations::auth::decrypt_token(&enc)
}

fn node_identity(state: &AppState) -> Result<NodeIdentity, String> {
    let db = state.db.lock().map_err(|e| e.to_string())?;
    store::load_or_create_identity(&db).map_err(|e| e.to_string())
}

async fn start_service(state: &AppState) -> Result<(), String> {
    let mut guard = state.team.service.lock().await;
    if guard.is_some() {
        return Ok(());
    }
    let raw = raw_license_key(state)?;
    let team = TeamIdentity::derive(&raw);
    let identity = Arc::new(node_identity(state)?);
    let discovery = Arc::new(MdnsDiscovery::new().map_err(|e| e.to_string())?);
    let svc = TeamService::start(
        state.db.clone(),
        identity,
        team.psk,
        team.team_pubid,
        discovery,
        state.team.discovered.clone(),
    )
    .await
    .map_err(|e| e.to_string())?;
    *guard = Some(svc);
    Ok(())
}

async fn stop_service(state: &AppState) {
    if let Some(svc) = state.team.service.lock().await.take() {
        svc.stop();
    }
    if let Ok(mut map) = state.team.discovered.lock() {
        map.clear();
    }
}

fn audit(state: &AppState, action: &str, node_id: &str, details: &str) {
    if let Ok(db) = state.db.lock() {
        let _ = write_audit_event(&db, action, "team", node_id, details);
    }
}

// ── Commands ────────────────────────────────────────────────────────────

#[tauri::command]
pub async fn team_status(state: State<'_, AppState>) -> Result<TeamStatus, String> {
    let entitled = guard::require(&state, Entitlement::TeamAudit).is_ok();
    let running = state.team.service.lock().await.is_some();
    let (enabled, node_id, display_name, fingerprint) = {
        let db = state.db.lock().map_err(|e| e.to_string())?;
        let enabled = store::get_setting(&db, store::K_ENABLED)
            .map_err(|e| e.to_string())?
            .as_deref()
            == Some("true");
        let id = store::load_or_create_identity(&db).map_err(|e| e.to_string())?;
        (
            enabled,
            id.node_id,
            id.display_name,
            id.keypair.public_hex(),
        )
    };
    Ok(TeamStatus {
        entitled,
        enabled,
        running,
        node_id,
        display_name,
        fingerprint,
    })
}

#[tauri::command]
pub async fn team_set_enabled(state: State<'_, AppState>, enabled: bool) -> Result<(), String> {
    guard::require(&state, Entitlement::TeamAudit)?;
    {
        let db = state.db.lock().map_err(|e| e.to_string())?;
        store::set_setting(
            &db,
            store::K_ENABLED,
            if enabled { "true" } else { "false" },
        )
        .map_err(|e| e.to_string())?;
    }
    let node_id = node_identity(&state)?.node_id;
    if enabled {
        start_service(&state).await?;
        audit(&state, "team_sharing_enabled", &node_id, "{}");
    } else {
        stop_service(&state).await;
        audit(&state, "team_sharing_disabled", &node_id, "{}");
    }
    Ok(())
}

#[tauri::command]
pub async fn team_set_display_name(state: State<'_, AppState>, name: String) -> Result<(), String> {
    guard::require(&state, Entitlement::TeamAudit)?;
    {
        let db = state.db.lock().map_err(|e| e.to_string())?;
        store::set_setting(&db, store::K_DISPLAY_NAME, name.trim()).map_err(|e| e.to_string())?;
    }
    // Re-advertise with the new name if currently running.
    let running = state.team.service.lock().await.is_some();
    if running {
        stop_service(&state).await;
        start_service(&state).await?;
    }
    Ok(())
}

#[tauri::command]
pub async fn team_list_peers(state: State<'_, AppState>) -> Result<Vec<PeerView>, String> {
    guard::require(&state, Entitlement::TeamAudit)?;
    let peers = {
        let db = state.db.lock().map_err(|e| e.to_string())?;
        store::list_peers(&db).map_err(|e| e.to_string())?
    };
    let online = state
        .team
        .discovered
        .lock()
        .map_err(|e| e.to_string())?
        .clone();
    Ok(merge_peer_views(peers, &online))
}

/// Pair (TOFU) a discovered peer: dial it, learn its static-key fingerprint, pin
/// it, and return the fingerprint for out-of-band verification.
#[tauri::command]
pub async fn team_pair_peer(state: State<'_, AppState>, node_id: String) -> Result<String, String> {
    guard::require(&state, Entitlement::TeamAudit)?;
    let peer = state
        .team
        .discovered
        .lock()
        .map_err(|e| e.to_string())?
        .get(&node_id)
        .cloned()
        .ok_or_else(|| "peer is not currently reachable on the network".to_string())?;

    let raw = raw_license_key(&state)?;
    let team = TeamIdentity::derive(&raw);
    let identity = Arc::new(node_identity(&state)?);
    let fp = dial_probe(peer.addr, identity, team.psk)
        .await
        .map_err(|e| e.to_string())?;
    {
        let db = state.db.lock().map_err(|e| e.to_string())?;
        store::record_seen(&db, &node_id, &peer.display_name).map_err(|e| e.to_string())?;
        store::pin_peer(&db, &node_id, &fp).map_err(|e| e.to_string())?;
    }
    audit(&state, "team_peer_paired", &node_id, "{}");
    Ok(fp)
}

#[tauri::command]
pub async fn team_unpair_peer(state: State<'_, AppState>, node_id: String) -> Result<(), String> {
    guard::require(&state, Entitlement::TeamAudit)?;
    {
        let db = state.db.lock().map_err(|e| e.to_string())?;
        store::remove_peer(&db, &node_id).map_err(|e| e.to_string())?;
    }
    audit(&state, "team_peer_unpaired", &node_id, "{}");
    Ok(())
}

#[tauri::command]
pub async fn team_list_peer_audit(
    state: State<'_, AppState>,
    origin_node_id: String,
    limit: Option<u32>,
) -> Result<Vec<AuditRecord>, String> {
    guard::require(&state, Entitlement::TeamAudit)?;
    let db = state.db.lock().map_err(|e| e.to_string())?;
    let mut stmt = db
        .prepare(
            "SELECT id, timestamp, action, entity_type, entity_id, user_id, details, prev_hash, entry_hash \
             FROM peer_audit_log WHERE origin_node_id = ?1 ORDER BY timestamp DESC, id DESC LIMIT ?2",
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(
            rusqlite::params![origin_node_id, limit.unwrap_or(500)],
            |r| {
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
            },
        )
        .map_err(|e| e.to_string())?
        .collect::<Result<_, _>>()
        .map_err(|e| e.to_string())?;
    Ok(rows)
}

#[derive(Serialize)]
pub struct PeerIssueSummary {
    pub id: String,
    pub title: String,
    pub severity: String,
    pub status: String,
    pub updated_at: String,
}

#[tauri::command]
pub async fn team_list_peer_issues(
    state: State<'_, AppState>,
    origin_node_id: String,
) -> Result<Vec<PeerIssueSummary>, String> {
    guard::require(&state, Entitlement::TeamAudit)?;
    let db = state.db.lock().map_err(|e| e.to_string())?;
    let mut stmt = db
        .prepare(
            "SELECT id, title, severity, status, updated_at FROM peer_issues \
             WHERE origin_node_id = ?1 ORDER BY updated_at DESC",
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([origin_node_id], |r| {
            Ok(PeerIssueSummary {
                id: r.get(0)?,
                title: r.get(1)?,
                severity: r.get(2)?,
                status: r.get(3)?,
                updated_at: r.get(4)?,
            })
        })
        .map_err(|e| e.to_string())?
        .collect::<Result<_, _>>()
        .map_err(|e| e.to_string())?;
    Ok(rows)
}

#[tauri::command]
pub async fn team_verify_peer_chain(
    state: State<'_, AppState>,
    origin_node_id: String,
) -> Result<ChainReport, String> {
    guard::require(&state, Entitlement::TeamAudit)?;
    let report = {
        let db = state.db.lock().map_err(|e| e.to_string())?;
        verify_stored_chain(&db, &origin_node_id)?
    };
    Ok(report)
}

/// Called at startup: if the user had sharing enabled and the node is entitled,
/// bring the supervisor back up. Best-effort; never blocks launch.
pub async fn resume_if_enabled(state: &AppState) {
    if guard::require(state, Entitlement::TeamAudit).is_err() {
        return;
    }
    let enabled = state
        .db
        .lock()
        .ok()
        .and_then(|db| store::get_setting(&db, store::K_ENABLED).ok().flatten())
        .as_deref()
        == Some("true");
    if enabled {
        if let Err(e) = start_service(state).await {
            tracing::warn!("team sharing failed to resume at startup: {e}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audit::log::write_audit_event;
    use crate::db::migrations::run_migrations;

    fn mem() -> Connection {
        let c = Connection::open_in_memory().unwrap();
        run_migrations(&c).unwrap();
        c
    }

    #[test]
    fn verify_stored_chain_ok_and_tampered() {
        let c = mem();
        // Import a good 2-entry chain into peer_audit_log via the sync importer path
        // by hand-building consistent hashes.
        let h1 =
            crate::audit::log::compute_entry_hash_parts("", "a1", "t", "act", "e", "1", "u", "{}");
        let h2 =
            crate::audit::log::compute_entry_hash_parts(&h1, "a2", "t", "act", "e", "2", "u", "{}");
        c.execute(
            "INSERT INTO peer_audit_log (origin_node_id,id,timestamp,action,entity_type,entity_id,user_id,details,prev_hash,entry_hash) \
             VALUES ('o','a1','t','act','e','1','u','{}','',?1),('o','a2','t','act','e','2','u','{}',?1,?2)",
            rusqlite::params![h1, h2],
        )
        .unwrap();
        let ok = verify_stored_chain(&c, "o").unwrap();
        assert!(ok.ok);
        assert_eq!(ok.verified, 2);

        // Corrupt a row.
        c.execute("UPDATE peer_audit_log SET details='x' WHERE id='a2'", [])
            .unwrap();
        let bad = verify_stored_chain(&c, "o").unwrap();
        assert!(!bad.ok);
        assert_eq!(bad.verified, 1);
        assert!(bad.error.is_some());
    }

    #[test]
    fn merge_peer_views_marks_online() {
        let c = mem();
        store::record_seen(&c, "n1", "One").unwrap();
        store::pin_peer(&c, "n2", "fp2").unwrap();
        let peers = store::list_peers(&c).unwrap();
        let mut online = HashMap::new();
        online.insert(
            "n1".to_string(),
            DiscoveredPeer {
                node_id: "n1".into(),
                display_name: "One".into(),
                pubid: "t".into(),
                addr: "127.0.0.1:1".parse().unwrap(),
            },
        );
        let views = merge_peer_views(peers, &online);
        let v1 = views.iter().find(|v| v.node_id == "n1").unwrap();
        let v2 = views.iter().find(|v| v.node_id == "n2").unwrap();
        assert!(v1.online && !v1.paired);
        assert!(!v2.online && v2.paired);
        assert_eq!(v2.fingerprint, "fp2");
    }

    #[test]
    fn audit_row_is_written_by_helper_shape() {
        // The team_* audit actions land in the local chain like any event.
        let c = mem();
        write_audit_event(&c, "team_sharing_enabled", "team", "node-x", "{}").unwrap();
        let action: String = c
            .query_row("SELECT action FROM audit_log LIMIT 1", [], |r| r.get(0))
            .unwrap();
        assert_eq!(action, "team_sharing_enabled");
    }
}
