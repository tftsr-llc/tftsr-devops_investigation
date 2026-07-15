// Copyright (c) 2025 Shaun Arman
// MIT License - see LICENSE file for details

//! Peer registry + sync bookkeeping for the team subsystem.
//!
//! Everything a peer sends is quarantined in the `peer_*` tables (migrations
//! 044–047). This module owns the `peer_nodes` registry and the
//! `peer_sync_state` high-water marks; the read-only replication of audit/issue
//! data lands in phase 7c on top of these tables.

use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

use super::transport::NodeKeypair;

/// Peer lifecycle status. String-backed to match the `peer_nodes.status` column.
pub mod status {
    /// Seen via discovery, not yet paired.
    pub const DISCOVERED: &str = "discovered";
    /// User-confirmed (TOFU); static key pinned.
    pub const PAIRED: &str = "paired";
    /// Actively pulling.
    pub const SYNCING: &str = "syncing";
    /// Last sync succeeded.
    pub const OK: &str = "ok";
    /// A replicated audit chain failed verification — surfaced, never repaired.
    pub const CHAIN_ERROR: &str = "chain_error";
    /// The peer's static key changed from the pinned value (re-pair required).
    pub const KEY_CHANGED: &str = "key_changed";
}

/// Datatype keys for `peer_sync_state.high_water`.
pub mod datatype {
    pub const AUDIT: &str = "audit";
    pub const ISSUES: &str = "issues";
}

/// A row of the `peer_nodes` registry.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PeerNode {
    pub node_id: String,
    pub display_name: String,
    /// Pinned static X25519 public key (base64), empty until paired.
    pub static_pubkey: String,
    pub paired: bool,
    pub status: String,
    pub last_error: String,
    pub first_seen: String,
    pub last_seen: String,
}

fn row_to_peer(row: &rusqlite::Row<'_>) -> rusqlite::Result<PeerNode> {
    Ok(PeerNode {
        node_id: row.get(0)?,
        display_name: row.get(1)?,
        static_pubkey: row.get(2)?,
        paired: row.get::<_, i64>(3)? != 0,
        status: row.get(4)?,
        last_error: row.get(5)?,
        first_seen: row.get(6)?,
        last_seen: row.get(7)?,
    })
}

const SELECT_COLS: &str =
    "node_id, display_name, static_pubkey, paired, status, last_error, first_seen, last_seen";

/// Record a peer seen via discovery. Inserts a new `discovered` row or refreshes
/// `last_seen` + `display_name` on an existing one — never downgrades pairing.
pub fn record_seen(conn: &Connection, node_id: &str, display_name: &str) -> anyhow::Result<()> {
    conn.execute(
        "INSERT INTO peer_nodes (node_id, display_name, status, last_seen)
             VALUES (?1, ?2, ?3, datetime('now'))
         ON CONFLICT(node_id) DO UPDATE SET
             display_name = excluded.display_name,
             last_seen = datetime('now')",
        rusqlite::params![node_id, display_name, status::DISCOVERED],
    )?;
    Ok(())
}

/// Pin a peer after a successful TOFU confirmation: store its static public key,
/// mark it paired. Idempotent.
pub fn pin_peer(conn: &Connection, node_id: &str, static_pubkey: &str) -> anyhow::Result<()> {
    let changed = conn.execute(
        "UPDATE peer_nodes SET static_pubkey = ?2, paired = 1, status = ?3, last_error = ''
         WHERE node_id = ?1",
        rusqlite::params![node_id, static_pubkey, status::PAIRED],
    )?;
    if changed == 0 {
        conn.execute(
            "INSERT INTO peer_nodes (node_id, display_name, static_pubkey, paired, status)
                 VALUES (?1, '', ?2, 1, ?3)",
            rusqlite::params![node_id, static_pubkey, status::PAIRED],
        )?;
    }
    Ok(())
}

/// Update a peer's status (and optional error string).
pub fn set_status(
    conn: &Connection,
    node_id: &str,
    status: &str,
    error: &str,
) -> anyhow::Result<()> {
    conn.execute(
        "UPDATE peer_nodes SET status = ?2, last_error = ?3, last_seen = datetime('now')
         WHERE node_id = ?1",
        rusqlite::params![node_id, status, error],
    )?;
    Ok(())
}

pub fn get_peer(conn: &Connection, node_id: &str) -> anyhow::Result<Option<PeerNode>> {
    let peer = conn
        .query_row(
            &format!("SELECT {SELECT_COLS} FROM peer_nodes WHERE node_id = ?1"),
            [node_id],
            row_to_peer,
        )
        .optional()?;
    Ok(peer)
}

pub fn list_peers(conn: &Connection) -> anyhow::Result<Vec<PeerNode>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT {SELECT_COLS} FROM peer_nodes ORDER BY paired DESC, last_seen DESC"
    ))?;
    let rows = stmt
        .query_map([], row_to_peer)?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

/// Remove a peer and purge all of its quarantined data. Returns whether a peer
/// row existed.
pub fn remove_peer(conn: &Connection, node_id: &str) -> anyhow::Result<bool> {
    for table in [
        "peer_audit_log",
        "peer_issues",
        "peer_resolution_steps",
        "peer_timeline_events",
        "peer_documents",
        "peer_sync_state",
    ] {
        conn.execute(
            &format!("DELETE FROM {table} WHERE origin_node_id = ?1"),
            [node_id],
        )?;
    }
    let removed = conn.execute("DELETE FROM peer_nodes WHERE node_id = ?1", [node_id])?;
    Ok(removed > 0)
}

/// Read the high-water mark for a (peer, datatype); `None` when nothing synced.
pub fn get_high_water(
    conn: &Connection,
    node_id: &str,
    datatype: &str,
) -> anyhow::Result<Option<String>> {
    let hw = conn
        .query_row(
            "SELECT high_water FROM peer_sync_state WHERE origin_node_id = ?1 AND datatype = ?2",
            rusqlite::params![node_id, datatype],
            |r| r.get::<_, String>(0),
        )
        .optional()?;
    Ok(hw)
}

/// Set the high-water mark for a (peer, datatype). Idempotent upsert.
pub fn set_high_water(
    conn: &Connection,
    node_id: &str,
    datatype: &str,
    high_water: &str,
) -> anyhow::Result<()> {
    conn.execute(
        "INSERT INTO peer_sync_state (origin_node_id, datatype, high_water, updated_at)
             VALUES (?1, ?2, ?3, datetime('now'))
         ON CONFLICT(origin_node_id, datatype) DO UPDATE SET
             high_water = excluded.high_water,
             updated_at = datetime('now')",
        rusqlite::params![node_id, datatype, high_water],
    )?;
    Ok(())
}

// ── Node identity + settings (persisted in the SQLCipher-encrypted DB) ──

const K_NODE_ID: &str = "team.node_id";
const K_KEYPAIR: &str = "team.keypair";
pub const K_DISPLAY_NAME: &str = "team.display_name";
pub const K_ENABLED: &str = "team.enabled";

pub fn get_setting(conn: &Connection, key: &str) -> anyhow::Result<Option<String>> {
    let v = conn
        .query_row("SELECT value FROM settings WHERE key = ?1", [key], |r| {
            r.get::<_, String>(0)
        })
        .optional()?;
    Ok(v)
}

pub fn set_setting(conn: &Connection, key: &str, value: &str) -> anyhow::Result<()> {
    conn.execute(
        "INSERT INTO settings (key, value, updated_at) VALUES (?1, ?2, datetime('now'))
         ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = datetime('now')",
        rusqlite::params![key, value],
    )?;
    Ok(())
}

/// This node's stable id + static keypair + display name.
pub struct NodeIdentity {
    pub node_id: String,
    pub keypair: NodeKeypair,
    pub display_name: String,
}

/// Load this node's identity, generating and persisting it on first use. The
/// keypair lives in the SQLCipher-encrypted DB (encrypted at rest).
pub fn load_or_create_identity(conn: &Connection) -> anyhow::Result<NodeIdentity> {
    let node_id = match get_setting(conn, K_NODE_ID)? {
        Some(id) => id,
        None => {
            let id = uuid::Uuid::now_v7().to_string();
            set_setting(conn, K_NODE_ID, &id)?;
            id
        }
    };
    let keypair = match get_setting(conn, K_KEYPAIR)? {
        Some(s) => NodeKeypair::from_storage(&s)?,
        None => {
            let kp = NodeKeypair::generate()?;
            set_setting(conn, K_KEYPAIR, &kp.to_storage())?;
            kp
        }
    };
    let display_name = get_setting(conn, K_DISPLAY_NAME)?.unwrap_or_default();
    Ok(NodeIdentity {
        node_id,
        keypair,
        display_name,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::migrations::run_migrations;

    fn db() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        run_migrations(&conn).unwrap();
        conn
    }

    #[test]
    fn record_seen_inserts_then_refreshes() {
        let conn = db();
        record_seen(&conn, "node-a", "Ada's Mac").unwrap();
        let p = get_peer(&conn, "node-a").unwrap().unwrap();
        assert_eq!(p.status, status::DISCOVERED);
        assert!(!p.paired);
        assert_eq!(p.display_name, "Ada's Mac");

        // Re-seeing updates the display name, does not create a duplicate.
        record_seen(&conn, "node-a", "Ada laptop").unwrap();
        assert_eq!(list_peers(&conn).unwrap().len(), 1);
        assert_eq!(
            get_peer(&conn, "node-a").unwrap().unwrap().display_name,
            "Ada laptop"
        );
    }

    #[test]
    fn record_seen_never_downgrades_a_paired_peer() {
        let conn = db();
        record_seen(&conn, "node-a", "Ada").unwrap();
        pin_peer(&conn, "node-a", "PUBKEY==").unwrap();
        record_seen(&conn, "node-a", "Ada").unwrap();
        let p = get_peer(&conn, "node-a").unwrap().unwrap();
        assert!(p.paired, "re-discovery must not unpair");
        assert_eq!(p.status, status::PAIRED);
        assert_eq!(p.static_pubkey, "PUBKEY==");
    }

    #[test]
    fn pin_peer_is_idempotent_and_works_before_discovery() {
        let conn = db();
        // Pin without a prior discovery row (defensive path).
        pin_peer(&conn, "node-x", "K1").unwrap();
        pin_peer(&conn, "node-x", "K1").unwrap();
        let p = get_peer(&conn, "node-x").unwrap().unwrap();
        assert!(p.paired);
        assert_eq!(p.static_pubkey, "K1");
        assert_eq!(list_peers(&conn).unwrap().len(), 1);
    }

    #[test]
    fn set_status_records_error() {
        let conn = db();
        record_seen(&conn, "n", "N").unwrap();
        set_status(&conn, "n", status::CHAIN_ERROR, "break at entry 42").unwrap();
        let p = get_peer(&conn, "n").unwrap().unwrap();
        assert_eq!(p.status, status::CHAIN_ERROR);
        assert_eq!(p.last_error, "break at entry 42");
    }

    #[test]
    fn high_water_round_trips_and_upserts() {
        let conn = db();
        assert_eq!(get_high_water(&conn, "n", datatype::AUDIT).unwrap(), None);
        set_high_water(&conn, "n", datatype::AUDIT, "hash-1").unwrap();
        assert_eq!(
            get_high_water(&conn, "n", datatype::AUDIT)
                .unwrap()
                .as_deref(),
            Some("hash-1")
        );
        set_high_water(&conn, "n", datatype::AUDIT, "hash-2").unwrap();
        assert_eq!(
            get_high_water(&conn, "n", datatype::AUDIT)
                .unwrap()
                .as_deref(),
            Some("hash-2")
        );
        // Independent per datatype.
        assert_eq!(get_high_water(&conn, "n", datatype::ISSUES).unwrap(), None);
    }

    #[test]
    fn remove_peer_purges_registry_and_quarantined_data() {
        let conn = db();
        pin_peer(&conn, "n", "K").unwrap();
        set_high_water(&conn, "n", datatype::AUDIT, "h").unwrap();
        conn.execute(
            "INSERT INTO peer_audit_log (origin_node_id, id, entry_hash) VALUES ('n','a1','h')",
            [],
        )
        .unwrap();

        assert!(remove_peer(&conn, "n").unwrap());
        assert!(get_peer(&conn, "n").unwrap().is_none());
        assert_eq!(get_high_water(&conn, "n", datatype::AUDIT).unwrap(), None);
        let left: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM peer_audit_log WHERE origin_node_id = 'n'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(left, 0);
        assert!(
            !remove_peer(&conn, "n").unwrap(),
            "second remove is a no-op"
        );
    }

    #[test]
    fn list_peers_orders_paired_first() {
        let conn = db();
        record_seen(&conn, "disc", "D").unwrap();
        pin_peer(&conn, "pair", "K").unwrap();
        let peers = list_peers(&conn).unwrap();
        assert_eq!(peers.len(), 2);
        assert_eq!(peers[0].node_id, "pair");
    }

    #[test]
    fn identity_is_generated_once_then_stable() {
        let conn = db();
        let a = load_or_create_identity(&conn).unwrap();
        let b = load_or_create_identity(&conn).unwrap();
        assert_eq!(a.node_id, b.node_id);
        assert_eq!(a.keypair.to_storage(), b.keypair.to_storage());
        assert!(!a.node_id.is_empty());
        assert_eq!(a.keypair.public.len(), 32);
    }

    #[test]
    fn settings_round_trip() {
        let conn = db();
        assert_eq!(get_setting(&conn, "k").unwrap(), None);
        set_setting(&conn, "k", "v1").unwrap();
        set_setting(&conn, "k", "v2").unwrap();
        assert_eq!(get_setting(&conn, "k").unwrap().as_deref(), Some("v2"));
    }
}
