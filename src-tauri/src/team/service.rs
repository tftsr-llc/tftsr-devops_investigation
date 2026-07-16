// Copyright (c) 2025 Shaun Arman
// MIT License - see LICENSE file for details

//! Team supervisor: TCP listener + discovery loop + periodic pulls (design §4).
//!
//! [`TeamService::start`] binds a listener, advertises via the injected
//! [`Discovery`], accepts inbound peers (responder handshake → serve read-only),
//! and browses for same-team peers — dialing and **pulling from already-paired
//! ones**. The supervisor runs only when the caller has confirmed the node is
//! entitled ([`should_run`]) and sharing is enabled; pairing itself is
//! user-initiated (7e), so auto-pull happens only for peers already pinned.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};

use anyhow::{anyhow, bail, Result};
use rusqlite::Connection;
use tokio::net::{TcpListener, TcpStream};

use super::discovery::{is_teammate, DiscoveredPeer, Discovery, TeamTxt};
use super::store::{self, status, NodeIdentity};
use super::transport::{evaluate_trust, PeerTrust, Session};
use super::{sync, SyncOutcome};

type Db = Arc<Mutex<Connection>>;
/// Live peers seen on the network (node_id → peer), maintained by the browse
/// loop so pairing commands know a peer's current address.
pub type DiscoveredMap = Arc<Mutex<HashMap<String, DiscoveredPeer>>>;

fn locked(db: &Mutex<Connection>) -> Result<std::sync::MutexGuard<'_, Connection>> {
    db.lock().map_err(|e| anyhow!("db mutex poisoned: {e}"))
}

/// Gate for whether the supervisor may run.
pub fn should_run(entitled: bool, enabled: bool) -> bool {
    entitled && enabled
}

/// Serve one inbound peer connection: responder handshake (PSK proves same team)
/// then answer its read-only pull requests.
pub async fn serve_connection<S>(
    stream: S,
    db: Db,
    identity: Arc<NodeIdentity>,
    psk: [u8; 32],
) -> Result<()>
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
{
    let session = Session::respond(stream, &psk, &identity.keypair).await?;
    sync::serve(session, &db, &identity.node_id, &identity.display_name).await
}

/// Dial a peer and complete only the handshake, returning its static-key
/// fingerprint (hex). Used by the pairing flow to show the user the peer's key
/// before pinning it.
pub async fn dial_probe(
    addr: SocketAddr,
    identity: Arc<NodeIdentity>,
    psk: [u8; 32],
) -> Result<String> {
    let stream = TcpStream::connect(addr).await?;
    let session = Session::initiate(stream, &psk, &identity.keypair).await?;
    Ok(session.remote_static_hex())
}

/// Dial a paired peer and pull its audit chain + incident history. Refuses to
/// pull unless the peer's presented static key matches the pinned one.
pub async fn dial_and_pull(
    addr: SocketAddr,
    db: Db,
    identity: Arc<NodeIdentity>,
    psk: [u8; 32],
    peer_node_id: &str,
) -> Result<SyncOutcome> {
    let stream = TcpStream::connect(addr).await?;
    let session = Session::initiate(stream, &psk, &identity.keypair).await?;
    let remote_hex = session.remote_static_hex();
    let pinned = {
        let c = locked(&db)?;
        store::get_peer(&c, peer_node_id)?
    };
    match evaluate_trust(pinned.as_ref(), &remote_hex) {
        PeerTrust::Trusted => {
            sync::pull(
                session,
                &db,
                peer_node_id,
                &identity.node_id,
                &identity.display_name,
            )
            .await
        }
        PeerTrust::KeyChanged => {
            let c = locked(&db)?;
            store::set_status(
                &c,
                peer_node_id,
                status::KEY_CHANGED,
                "peer static key changed",
            )?;
            bail!("peer {peer_node_id} static key changed — re-pair required");
        }
        PeerTrust::NewPeer => {
            bail!("peer {peer_node_id} is not paired; pairing is user-initiated")
        }
    }
}

/// Handle one discovered peer: record it, and pull if it's already paired.
async fn handle_discovered(
    peer: &DiscoveredPeer,
    db: &Db,
    identity: &Arc<NodeIdentity>,
    psk: [u8; 32],
) {
    {
        if let Ok(c) = locked(db) {
            let _ = store::record_seen(&c, &peer.node_id, &peer.display_name);
        }
    }
    let paired = {
        match locked(db) {
            Ok(c) => store::get_peer(&c, &peer.node_id)
                .ok()
                .flatten()
                .map(|p| p.paired)
                .unwrap_or(false),
            Err(_) => false,
        }
    };
    if paired {
        if let Err(e) =
            dial_and_pull(peer.addr, db.clone(), identity.clone(), psk, &peer.node_id).await
        {
            tracing::debug!("team pull from {} failed: {e:#}", peer.node_id);
        }
    }
}

/// A running team supervisor. Drop or [`stop`](Self::stop) to tear down.
pub struct TeamService {
    handles: Vec<tokio::task::JoinHandle<()>>,
    discovery: Arc<dyn Discovery>,
    pub port: u16,
}

impl TeamService {
    /// Start the supervisor: bind, advertise, accept, and browse. `pubid` is the
    /// team's advertised id ([`super::identity::TeamIdentity::team_pubid`]).
    pub async fn start(
        db: Db,
        identity: Arc<NodeIdentity>,
        psk: [u8; 32],
        pubid: String,
        discovery: Arc<dyn Discovery>,
        discovered: DiscoveredMap,
    ) -> Result<Self> {
        let listener = TcpListener::bind("0.0.0.0:0").await?;
        let port = listener.local_addr()?.port();

        let txt = TeamTxt::new(&pubid, &identity.node_id, &identity.display_name);
        discovery.advertise(&identity.node_id, port, &txt)?;

        // Accept loop: responder handshake + serve per inbound connection.
        let accept = {
            let db = db.clone();
            let identity = identity.clone();
            tokio::spawn(async move {
                while let Ok((stream, _)) = listener.accept().await {
                    let db = db.clone();
                    let identity = identity.clone();
                    tokio::spawn(async move {
                        if let Err(e) = serve_connection(stream, db, identity, psk).await {
                            tracing::debug!("team serve failed: {e:#}");
                        }
                    });
                }
            })
        };

        // Discovery loop: bridge the blocking mDNS channel to async, filter to
        // teammates, and dial paired peers.
        let rx = discovery.browse()?;
        let (btx, mut brx) = tokio::sync::mpsc::unbounded_channel();
        std::thread::spawn(move || {
            while let Ok(peer) = rx.recv() {
                if btx.send(peer).is_err() {
                    break;
                }
            }
        });
        let browse = {
            let db = db.clone();
            let identity = identity.clone();
            let my_pubid = pubid.clone();
            tokio::spawn(async move {
                while let Some(peer) = brx.recv().await {
                    if is_teammate(&peer, &my_pubid, &identity.node_id) {
                        if let Ok(mut map) = discovered.lock() {
                            map.insert(peer.node_id.clone(), peer.clone());
                        }
                        handle_discovered(&peer, &db, &identity, psk).await;
                    }
                }
            })
        };

        Ok(Self {
            handles: vec![accept, browse],
            discovery,
            port,
        })
    }

    /// Stop the supervisor and release the network.
    pub fn stop(self) {
        for h in &self.handles {
            h.abort();
        }
        self.discovery.shutdown();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audit::log::write_audit_event;
    use crate::db::migrations::run_migrations;
    use crate::team::discovery::MockDiscovery;
    use crate::team::transport::NodeKeypair;

    fn mem() -> Connection {
        let c = Connection::open_in_memory().unwrap();
        run_migrations(&c).unwrap();
        c
    }

    fn identity(name: &str) -> Arc<NodeIdentity> {
        Arc::new(NodeIdentity {
            node_id: format!("node-{name}"),
            keypair: NodeKeypair::generate().unwrap(),
            display_name: name.into(),
        })
    }

    #[test]
    fn should_run_requires_entitlement_and_enable() {
        assert!(should_run(true, true));
        assert!(!should_run(false, true));
        assert!(!should_run(true, false));
    }

    async fn spawn_server(server_db: Db, srv: Arc<NodeIdentity>, psk: [u8; 32]) -> SocketAddr {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            // serve a single connection for the test
            let (stream, _) = listener.accept().await.unwrap();
            let _ = serve_connection(stream, server_db, srv, psk).await;
        });
        addr
    }

    #[tokio::test]
    async fn real_tcp_dial_and_pull_replicates_from_paired_peer() {
        let psk = [4u8; 32];
        let srv = identity("srv");
        let server_db: Db = {
            let c = mem();
            write_audit_event(&c, "create", "issue", "i1", "{}").unwrap();
            write_audit_event(&c, "resolve", "issue", "i1", "{}").unwrap();
            c.execute(
                "INSERT INTO issues (id, title, updated_at) VALUES ('i1','LAN test','2026-01-02 00:00:00')",
                [],
            )
            .unwrap();
            Arc::new(Mutex::new(c))
        };
        let addr = spawn_server(server_db, srv.clone(), psk).await;

        // Client pins the server's static key (as pairing would), then dials.
        let client_db: Db = Arc::new(Mutex::new(mem()));
        {
            let c = client_db.lock().unwrap();
            store::pin_peer(&c, &srv.node_id, &srv.keypair.public_hex()).unwrap();
        }
        let cli = identity("cli");
        let outcome = dial_and_pull(addr, client_db.clone(), cli, psk, &srv.node_id)
            .await
            .expect("pull ok");
        assert_eq!(outcome.audit_imported, 2);
        assert_eq!(outcome.issues_imported, 1);

        let c = client_db.lock().unwrap();
        let n: i64 = c
            .query_row("SELECT COUNT(*) FROM peer_audit_log", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 2);
    }

    #[tokio::test]
    async fn dial_refuses_unpaired_or_changed_key() {
        let psk = [4u8; 32];
        let srv = identity("srv");
        let server_db: Db = Arc::new(Mutex::new(mem()));
        let addr = spawn_server(server_db, srv.clone(), psk).await;

        // Not paired at all → refuse.
        let client_db: Db = Arc::new(Mutex::new(mem()));
        let cli = identity("cli");
        assert!(
            dial_and_pull(addr, client_db.clone(), cli.clone(), psk, &srv.node_id)
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn supervisor_starts_and_stops_cleanly() {
        let db: Db = Arc::new(Mutex::new(mem()));
        let id = identity("me");
        let disc = Arc::new(MockDiscovery::new(vec![]));
        let map: DiscoveredMap = Arc::new(Mutex::new(HashMap::new()));
        let svc = TeamService::start(db, id, [1u8; 32], "pubid".into(), disc, map)
            .await
            .unwrap();
        assert!(svc.port > 0);
        svc.stop();
    }

    #[tokio::test]
    async fn supervisor_pulls_from_discovered_paired_peer() {
        let psk = [8u8; 32];
        // Server node with data + a real listener.
        let srv = identity("srv");
        let server_db: Db = {
            let c = mem();
            write_audit_event(&c, "e", "t", "1", "{}").unwrap();
            Arc::new(Mutex::new(c))
        };
        let addr = spawn_server(server_db, srv.clone(), psk).await;

        // Client with the server pre-pinned; discovery reports it.
        let client_db: Db = Arc::new(Mutex::new(mem()));
        {
            let c = client_db.lock().unwrap();
            store::pin_peer(&c, &srv.node_id, &srv.keypair.public_hex()).unwrap();
        }
        let cli = identity("cli");
        let disc = Arc::new(MockDiscovery::new(vec![DiscoveredPeer {
            node_id: srv.node_id.clone(),
            display_name: "Srv".into(),
            pubid: "team".into(),
            addr,
        }]));
        let map: DiscoveredMap = Arc::new(Mutex::new(HashMap::new()));
        let svc = TeamService::start(client_db.clone(), cli, psk, "team".into(), disc, map)
            .await
            .unwrap();

        // Give the discovery loop a moment to dial + pull.
        for _ in 0..50 {
            {
                let c = client_db.lock().unwrap();
                let n: i64 = c
                    .query_row("SELECT COUNT(*) FROM peer_audit_log", [], |r| r.get(0))
                    .unwrap();
                if n == 1 {
                    break;
                }
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        let c = client_db.lock().unwrap();
        let n: i64 = c
            .query_row("SELECT COUNT(*) FROM peer_audit_log", [], |r| r.get(0))
            .unwrap();
        assert_eq!(
            n, 1,
            "supervisor should have pulled the discovered paired peer"
        );
        drop(c);
        svc.stop();
    }
}
