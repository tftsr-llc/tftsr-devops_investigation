// Copyright (c) 2025 Shaun Arman
// MIT License - see LICENSE file for details

//! Team identity derived from the Team license key.
//!
//! From the raw license key `K` we derive (HKDF-SHA256, salt `trcaa-team-v1`):
//! - `team_root` (32 B, secret) — the root the other values expand from.
//! - `team_pubid` — `HMAC(team_root, "public-id")[..8]` as hex; **advertised** in
//!   the mDNS TXT record so only same-team nodes bother to pair. It is an HMAC
//!   output, so knowing it does not reveal `K`.
//! - `psk` (32 B, secret) — the Noise pre-shared key (§8); proves same-team
//!   membership by completing the handshake, never transmitted.
//!
//! The license key never leaves the device and nothing here is persisted; the
//! identity is recomputed in memory from the key whenever the team service runs.

use hkdf::Hkdf;
use hmac::{Hmac, Mac};
use sha2::Sha256;

const SALT: &[u8] = b"trcaa-team-v1";
type HmacSha256 = Hmac<Sha256>;

/// Derived team identity. `team_root` and `psk` are secret; only `team_pubid`
/// is safe to put on the wire.
#[derive(Clone)]
pub struct TeamIdentity {
    pub team_root: [u8; 32],
    pub team_pubid: String,
    pub psk: [u8; 32],
}

impl TeamIdentity {
    /// Derive the team identity from the raw Team license key.
    pub fn derive(license_key: &str) -> Self {
        let hk = Hkdf::<Sha256>::new(Some(SALT), license_key.as_bytes());
        let mut team_root = [0u8; 32];
        hk.expand(b"root", &mut team_root)
            .expect("32 is a valid HKDF-SHA256 output length");
        let mut psk = [0u8; 32];
        hk.expand(b"pairing-psk", &mut psk)
            .expect("32 is a valid HKDF-SHA256 output length");

        let mut mac = HmacSha256::new_from_slice(&team_root).expect("HMAC accepts any key length");
        mac.update(b"public-id");
        let tag = mac.finalize().into_bytes();
        let team_pubid = to_hex(&tag[..8]);

        Self {
            team_root,
            team_pubid,
            psk,
        }
    }
}

// Deliberately keep the secret material out of Debug output.
impl std::fmt::Debug for TeamIdentity {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TeamIdentity")
            .field("team_pubid", &self.team_pubid)
            .field("team_root", &"<redacted>")
            .field("psk", &"<redacted>")
            .finish()
    }
}

fn to_hex(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        s.push_str(&format!("{b:02x}"));
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn derivation_is_deterministic() {
        let a = TeamIdentity::derive("TRCAA-TEAM-KEY-1");
        let b = TeamIdentity::derive("TRCAA-TEAM-KEY-1");
        assert_eq!(a.team_pubid, b.team_pubid);
        assert_eq!(a.team_root, b.team_root);
        assert_eq!(a.psk, b.psk);
    }

    #[test]
    fn different_keys_yield_different_identities() {
        let a = TeamIdentity::derive("TRCAA-TEAM-KEY-1");
        let b = TeamIdentity::derive("TRCAA-TEAM-KEY-2");
        assert_ne!(a.team_pubid, b.team_pubid);
        assert_ne!(a.team_root, b.team_root);
        assert_ne!(a.psk, b.psk);
    }

    #[test]
    fn pubid_is_16_hex_chars_and_distinct_from_secrets() {
        let id = TeamIdentity::derive("TRCAA-TEAM-KEY-1");
        assert_eq!(id.team_pubid.len(), 16); // 8 bytes -> 16 hex chars
        assert!(id.team_pubid.chars().all(|c| c.is_ascii_hexdigit()));
        // The advertised id must not be a prefix of the secret root's hex.
        assert_ne!(to_hex(&id.team_root), id.team_pubid);
    }

    #[test]
    fn root_and_psk_are_independent() {
        let id = TeamIdentity::derive("TRCAA-TEAM-KEY-1");
        assert_ne!(id.team_root, id.psk);
    }

    #[test]
    fn debug_does_not_leak_secrets() {
        let id = TeamIdentity::derive("super-secret-key");
        let dbg = format!("{id:?}");
        assert!(dbg.contains("team_pubid"));
        assert!(dbg.contains("<redacted>"));
        assert!(!dbg.contains(&to_hex(&id.psk)));
    }
}
