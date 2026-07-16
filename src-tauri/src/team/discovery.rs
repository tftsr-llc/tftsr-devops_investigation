// Copyright (c) 2025 Shaun Arman
// MIT License - see LICENSE file for details

//! LAN peer discovery via mDNS / DNS-SD (design §6).
//!
//! Nodes advertise `_trcaa-team._tcp` with a TXT record carrying the
//! non-reversible [`TeamTxt::pubid`] (so only same-team nodes bother to pair),
//! a stable per-install `node` id, and a display `name`. Discovery is abstracted
//! behind the [`Discovery`] trait so the supervisor and its tests don't depend
//! on a live network — [`MockDiscovery`] feeds peers directly.

use std::net::SocketAddr;
use std::sync::mpsc::Receiver;

use anyhow::{Context, Result};

pub const SERVICE_TYPE: &str = "_trcaa-team._tcp.local.";
pub const PROTO_VERSION: &str = "1";

/// The advertised TXT record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TeamTxt {
    /// Non-reversible team id (`identity::TeamIdentity::team_pubid`).
    pub pubid: String,
    /// Stable per-install node id.
    pub node: String,
    /// User-chosen display name.
    pub name: String,
    pub proto: String,
}

impl TeamTxt {
    pub fn new(pubid: &str, node: &str, name: &str) -> Self {
        Self {
            pubid: pubid.into(),
            node: node.into(),
            name: name.into(),
            proto: PROTO_VERSION.into(),
        }
    }

    /// TXT key/value pairs for the mDNS record.
    pub fn to_properties(&self) -> Vec<(String, String)> {
        vec![
            ("pubid".into(), self.pubid.clone()),
            ("node".into(), self.node.clone()),
            ("name".into(), self.name.clone()),
            ("proto".into(), self.proto.clone()),
        ]
    }

    pub fn from_lookup(get: impl Fn(&str) -> Option<String>) -> Option<Self> {
        Some(Self {
            pubid: get("pubid")?,
            node: get("node")?,
            name: get("name").unwrap_or_default(),
            proto: get("proto").unwrap_or_else(|| PROTO_VERSION.into()),
        })
    }
}

/// A peer found on the network.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiscoveredPeer {
    pub node_id: String,
    pub display_name: String,
    pub pubid: String,
    pub addr: SocketAddr,
}

/// Discovery backend — advertise this node and browse for peers.
pub trait Discovery: Send + Sync + 'static {
    /// Start advertising this node's service.
    fn advertise(&self, instance: &str, port: u16, txt: &TeamTxt) -> Result<()>;
    /// Begin browsing; peers arrive on the returned channel until dropped.
    fn browse(&self) -> Result<Receiver<DiscoveredPeer>>;
    /// Stop advertising/browsing and release resources.
    fn shutdown(&self);
}

/// Decide whether a discovered peer belongs to our team and isn't us.
pub fn is_teammate(peer: &DiscoveredPeer, my_pubid: &str, my_node_id: &str) -> bool {
    peer.pubid == my_pubid && peer.node_id != my_node_id && !peer.node_id.is_empty()
}

// ── Real mDNS backend ───────────────────────────────────────────────────

/// `mdns-sd`-backed discovery. Advertises and browses `_trcaa-team._tcp`.
pub struct MdnsDiscovery {
    daemon: mdns_sd::ServiceDaemon,
}

impl MdnsDiscovery {
    pub fn new() -> Result<Self> {
        let daemon = mdns_sd::ServiceDaemon::new().context("start mDNS daemon")?;
        Ok(Self { daemon })
    }
}

impl Discovery for MdnsDiscovery {
    fn advertise(&self, instance: &str, port: u16, txt: &TeamTxt) -> Result<()> {
        let props = txt.to_properties();
        let host = format!("{}.local.", sanitize(instance));
        let info = mdns_sd::ServiceInfo::new(
            SERVICE_TYPE,
            instance,
            &host,
            "", // let mdns-sd auto-detect addresses
            port,
            &props[..],
        )
        .context("build mDNS ServiceInfo")?
        .enable_addr_auto();
        self.daemon
            .register(info)
            .context("register mDNS service")?;
        Ok(())
    }

    fn browse(&self) -> Result<Receiver<DiscoveredPeer>> {
        let events = self.daemon.browse(SERVICE_TYPE).context("browse mDNS")?;
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            while let Ok(event) = events.recv() {
                if let mdns_sd::ServiceEvent::ServiceResolved(info) = event {
                    if let Some(peer) = peer_from_service(&info) {
                        if tx.send(peer).is_err() {
                            break; // consumer gone
                        }
                    }
                }
            }
        });
        Ok(rx)
    }

    fn shutdown(&self) {
        let _ = self.daemon.shutdown();
    }
}

fn peer_from_service(info: &mdns_sd::ServiceInfo) -> Option<DiscoveredPeer> {
    let txt = TeamTxt::from_lookup(|k| info.get_property_val_str(k).map(|s| s.to_string()))?;
    let addr = info
        .get_addresses()
        .iter()
        .next()
        .map(|ip| SocketAddr::new(*ip, info.get_port()))?;
    Some(DiscoveredPeer {
        node_id: txt.node,
        display_name: txt.name,
        pubid: txt.pubid,
        addr,
    })
}

fn sanitize(name: &str) -> String {
    name.chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect()
}

// ── Mock backend (tests / offline) ──────────────────────────────────────

/// In-memory discovery for tests: `browse()` yields the preset peers.
pub struct MockDiscovery {
    peers: std::sync::Mutex<Vec<DiscoveredPeer>>,
}

impl MockDiscovery {
    pub fn new(peers: Vec<DiscoveredPeer>) -> Self {
        Self {
            peers: std::sync::Mutex::new(peers),
        }
    }
}

impl Discovery for MockDiscovery {
    fn advertise(&self, _instance: &str, _port: u16, _txt: &TeamTxt) -> Result<()> {
        Ok(())
    }
    fn browse(&self) -> Result<Receiver<DiscoveredPeer>> {
        let (tx, rx) = std::sync::mpsc::channel();
        for p in self.peers.lock().unwrap().iter().cloned() {
            let _ = tx.send(p);
        }
        Ok(rx)
    }
    fn shutdown(&self) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    fn peer(node: &str, pubid: &str) -> DiscoveredPeer {
        DiscoveredPeer {
            node_id: node.into(),
            display_name: "N".into(),
            pubid: pubid.into(),
            addr: "127.0.0.1:9000".parse().unwrap(),
        }
    }

    #[test]
    fn txt_round_trips_through_properties() {
        let txt = TeamTxt::new("abcd1234", "node-1", "Ada's Mac");
        let props = txt.to_properties();
        let lookup = |k: &str| props.iter().find(|(pk, _)| pk == k).map(|(_, v)| v.clone());
        assert_eq!(TeamTxt::from_lookup(lookup), Some(txt));
    }

    #[test]
    fn from_lookup_requires_pubid_and_node() {
        assert!(TeamTxt::from_lookup(|k| (k == "pubid").then(|| "x".into())).is_none());
        assert!(TeamTxt::from_lookup(|k| match k {
            "pubid" => Some("x".into()),
            "node" => Some("n".into()),
            _ => None,
        })
        .is_some());
    }

    #[test]
    fn is_teammate_filters_team_and_self() {
        assert!(is_teammate(&peer("n2", "team-a"), "team-a", "n1"));
        assert!(!is_teammate(&peer("n2", "team-b"), "team-a", "n1")); // other team
        assert!(!is_teammate(&peer("n1", "team-a"), "team-a", "n1")); // self
        assert!(!is_teammate(&peer("", "team-a"), "team-a", "n1")); // no id
    }

    #[test]
    fn mock_discovery_yields_preset_peers() {
        let d = MockDiscovery::new(vec![peer("n2", "t"), peer("n3", "t")]);
        d.advertise("me", 1234, &TeamTxt::new("t", "n1", "Me"))
            .unwrap();
        let rx = d.browse().unwrap();
        let got: Vec<_> = rx.iter().collect();
        assert_eq!(got.len(), 2);
        d.shutdown();
    }
}
