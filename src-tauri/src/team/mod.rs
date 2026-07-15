// Copyright (c) 2025 Shaun Arman
// MIT License - see LICENSE file for details

//! Team shared audit trail (Phase 7, `TEAM_AUDIT`).
//!
//! Peer-to-peer, server-less sharing of the hash-chained audit trail and
//! incident history across same-team installs on a LAN. Peers authenticate by
//! proving they hold the same Team license key (a PSK derived from it, §5 of the
//! design), replicate each other's data **read-only**, and quarantine everything
//! a peer sends in the `peer_*` tables.
//!
//! See `docs/plans/team-audit-sharing-design.md`. Built in phases: 7a identity +
//! store (this), 7b transport/pairing, 7c sync, 7d discovery, 7e commands,
//! 7f UI.

pub mod commands;
pub mod discovery;
pub mod identity;
pub mod service;
pub mod store;
pub mod sync;
pub mod transport;

pub use commands::TeamRuntime;
pub use identity::TeamIdentity;
pub use service::TeamService;
pub use store::{NodeIdentity, PeerNode};
pub use sync::SyncOutcome;
pub use transport::{NodeKeypair, PeerTrust, Session};
