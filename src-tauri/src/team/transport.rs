// Copyright (c) 2025 Shaun Arman
// MIT License - see LICENSE file for details

//! Authenticated, encrypted peer transport over the Noise Protocol.
//!
//! Pattern **`Noise_XXpsk3_25519_ChaChaPoly_BLAKE2s`** (design §8):
//! - The **PSK** (derived from the Team license key, [`super::identity`]) gates
//!   membership — a party without it cannot complete the handshake, so a
//!   successful handshake *is* the same-team proof. No key material is on the
//!   wire.
//! - The `XX` pattern exchanges each node's **static X25519 key** inside the
//!   encrypted handshake; that key is the peer's stable identity, TOFU-pinned in
//!   `peer_nodes` (see [`evaluate_trust`]).
//! - After the handshake, [`Session`] frames length-prefixed, AEAD-encrypted
//!   application messages (chunked to respect Noise's 64 KiB message limit).

use anyhow::{bail, Context, Result};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

use super::store::PeerNode;

const PARAMS: &str = "Noise_XXpsk3_25519_ChaChaPoly_BLAKE2s";
const MAX_NOISE_MSG: usize = 65535;
const AEAD_TAG: usize = 16;
const MAX_CHUNK_PLAINTEXT: usize = MAX_NOISE_MSG - AEAD_TAG;
/// Hard cap on a single logical message (defends against a peer announcing a
/// huge length to exhaust memory). Audit/issue batches are paged well under this.
const MAX_MESSAGE: usize = 64 * 1024 * 1024;

fn params() -> snow::params::NoiseParams {
    PARAMS.parse().expect("static Noise params string is valid")
}

fn to_hex(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        s.push_str(&format!("{b:02x}"));
    }
    s
}

/// A node's persistent static X25519 identity keypair.
#[derive(Clone)]
pub struct NodeKeypair {
    pub private: Vec<u8>,
    pub public: Vec<u8>,
}

impl NodeKeypair {
    /// Generate a fresh static keypair.
    pub fn generate() -> Result<Self> {
        let kp = snow::Builder::new(params())
            .generate_keypair()
            .context("generate Noise static keypair")?;
        Ok(Self {
            private: kp.private,
            public: kp.public,
        })
    }

    pub fn from_parts(private: Vec<u8>, public: Vec<u8>) -> Self {
        Self { private, public }
    }

    /// Hex fingerprint of the public key — the pin identity stored in `peer_nodes`.
    pub fn public_hex(&self) -> String {
        to_hex(&self.public)
    }

    /// Serialize as `privhex:pubhex` for at-rest storage (in the SQLCipher DB).
    pub fn to_storage(&self) -> String {
        format!("{}:{}", to_hex(&self.private), to_hex(&self.public))
    }

    /// Parse a `privhex:pubhex` storage string.
    pub fn from_storage(s: &str) -> Result<Self> {
        let (priv_hex, pub_hex) = s.split_once(':').context("malformed keypair storage")?;
        Ok(Self {
            private: from_hex(priv_hex).context("bad private key hex")?,
            public: from_hex(pub_hex).context("bad public key hex")?,
        })
    }
}

fn from_hex(s: &str) -> Result<Vec<u8>> {
    if !s.len().is_multiple_of(2) {
        bail!("odd-length hex");
    }
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).context("invalid hex digit"))
        .collect()
}

impl std::fmt::Debug for NodeKeypair {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NodeKeypair")
            .field("public", &self.public_hex())
            .field("private", &"<redacted>")
            .finish()
    }
}

/// TOFU trust decision for a peer whose static key we just learned.
#[derive(Debug, PartialEq, Eq)]
pub enum PeerTrust {
    /// Pinned key matches — proceed.
    Trusted,
    /// Never paired before — needs an explicit user confirmation (TOFU).
    NewPeer,
    /// Pinned key differs from what the peer presented — refuse, require re-pair.
    KeyChanged,
}

/// Decide whether to trust a peer given its pinned record and the static key it
/// presented in the handshake.
pub fn evaluate_trust(pinned: Option<&PeerNode>, remote_static_hex: &str) -> PeerTrust {
    match pinned {
        Some(p) if p.paired && !p.static_pubkey.is_empty() => {
            if constant_time_eq(p.static_pubkey.as_bytes(), remote_static_hex.as_bytes()) {
                PeerTrust::Trusted
            } else {
                PeerTrust::KeyChanged
            }
        }
        _ => PeerTrust::NewPeer,
    }
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

/// An established Noise transport session over stream `S`.
pub struct Session<S> {
    stream: S,
    transport: snow::TransportState,
    remote_static: Vec<u8>,
}

impl<S> Session<S>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    /// Run the initiator side of the `XXpsk3` handshake.
    pub async fn initiate(stream: S, psk: &[u8; 32], keypair: &NodeKeypair) -> Result<Self> {
        let hs = snow::Builder::new(params())
            .local_private_key(&keypair.private)
            .psk(3, psk)
            .build_initiator()
            .context("build Noise initiator")?;
        Self::drive(stream, hs, true).await
    }

    /// Run the responder side of the `XXpsk3` handshake.
    pub async fn respond(stream: S, psk: &[u8; 32], keypair: &NodeKeypair) -> Result<Self> {
        let hs = snow::Builder::new(params())
            .local_private_key(&keypair.private)
            .psk(3, psk)
            .build_responder()
            .context("build Noise responder")?;
        Self::drive(stream, hs, false).await
    }

    async fn drive(mut stream: S, mut hs: snow::HandshakeState, initiator: bool) -> Result<Self> {
        let mut buf = vec![0u8; MAX_NOISE_MSG];
        // XX is three messages: initiator writes 1 & 3, responder writes 2.
        let order = if initiator {
            [true, false, true]
        } else {
            [false, true, false]
        };
        for write_turn in order {
            if hs.is_handshake_finished() {
                break;
            }
            if write_turn {
                let n = hs
                    .write_message(&[], &mut buf)
                    .context("noise handshake write")?;
                write_handshake(&mut stream, &buf[..n]).await?;
            } else {
                let msg = read_handshake(&mut stream).await?;
                hs.read_message(&msg, &mut buf)
                    .context("noise handshake read (PSK/team mismatch?)")?;
            }
        }
        let remote_static = hs
            .get_remote_static()
            .context("peer presented no static key")?
            .to_vec();
        let transport = hs
            .into_transport_mode()
            .context("enter noise transport mode")?;
        Ok(Self {
            stream,
            transport,
            remote_static,
        })
    }

    /// The peer's static public key (hex) — its TOFU pin identity.
    pub fn remote_static_hex(&self) -> String {
        to_hex(&self.remote_static)
    }

    /// Send one logical application message (AEAD-encrypted, chunked).
    pub async fn send(&mut self, msg: &[u8]) -> Result<()> {
        if msg.len() > MAX_MESSAGE {
            bail!("outbound message too large: {} bytes", msg.len());
        }
        self.stream.write_u32(msg.len() as u32).await?;
        let mut buf = vec![0u8; MAX_NOISE_MSG];
        for chunk in msg.chunks(MAX_CHUNK_PLAINTEXT) {
            let n = self
                .transport
                .write_message(chunk, &mut buf)
                .context("noise encrypt")?;
            self.stream.write_u16(n as u16).await?;
            self.stream.write_all(&buf[..n]).await?;
        }
        self.stream.flush().await?;
        Ok(())
    }

    /// Receive one logical application message.
    pub async fn recv(&mut self) -> Result<Vec<u8>> {
        let total = self.stream.read_u32().await? as usize;
        if total > MAX_MESSAGE {
            bail!("inbound message too large: {total} bytes");
        }
        let mut out = Vec::with_capacity(total.min(MAX_MESSAGE));
        let mut buf = vec![0u8; MAX_NOISE_MSG];
        while out.len() < total {
            let clen = self.stream.read_u16().await? as usize;
            if clen > MAX_NOISE_MSG {
                bail!("oversized noise frame: {clen}");
            }
            let mut ct = vec![0u8; clen];
            self.stream.read_exact(&mut ct).await?;
            let n = self
                .transport
                .read_message(&ct, &mut buf)
                .context("noise decrypt")?;
            out.extend_from_slice(&buf[..n]);
            if n == 0 {
                bail!("peer closed message early");
            }
        }
        Ok(out)
    }
}

async fn write_handshake<W: AsyncWrite + Unpin>(w: &mut W, data: &[u8]) -> Result<()> {
    w.write_u16(data.len() as u16).await?;
    w.write_all(data).await?;
    w.flush().await?;
    Ok(())
}

async fn read_handshake<R: AsyncRead + Unpin>(r: &mut R) -> Result<Vec<u8>> {
    let len = r.read_u16().await? as usize;
    let mut buf = vec![0u8; len];
    r.read_exact(&mut buf).await?;
    Ok(buf)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn peer(pubkey_hex: &str, paired: bool) -> PeerNode {
        PeerNode {
            node_id: "n".into(),
            display_name: "N".into(),
            static_pubkey: pubkey_hex.into(),
            paired,
            status: "paired".into(),
            last_error: String::new(),
            first_seen: String::new(),
            last_seen: String::new(),
        }
    }

    #[test]
    fn trust_matches_pinned_key() {
        let p = peer("aabb", true);
        assert_eq!(evaluate_trust(Some(&p), "aabb"), PeerTrust::Trusted);
        assert_eq!(evaluate_trust(Some(&p), "ccdd"), PeerTrust::KeyChanged);
    }

    #[test]
    fn trust_new_peer_when_unpinned() {
        assert_eq!(evaluate_trust(None, "aabb"), PeerTrust::NewPeer);
        let unpaired = peer("", false);
        assert_eq!(evaluate_trust(Some(&unpaired), "aabb"), PeerTrust::NewPeer);
    }

    async fn handshake_pair(
        psk_a: [u8; 32],
        psk_b: [u8; 32],
    ) -> (
        Result<Session<tokio::io::DuplexStream>>,
        Result<Session<tokio::io::DuplexStream>>,
        NodeKeypair,
        NodeKeypair,
    ) {
        let (a, b) = tokio::io::duplex(64 * 1024);
        let ka = NodeKeypair::generate().unwrap();
        let kb = NodeKeypair::generate().unwrap();
        let (ra, rb) = tokio::join!(
            Session::initiate(a, &psk_a, &ka),
            Session::respond(b, &psk_b, &kb),
        );
        (ra, rb, ka, kb)
    }

    #[tokio::test]
    async fn handshake_succeeds_and_exchanges_static_keys() {
        let psk = [7u8; 32];
        let (ra, rb, ka, kb) = handshake_pair(psk, psk).await;
        let sa = ra.expect("initiator ok");
        let sb = rb.expect("responder ok");
        // Each side learns the other's static public key.
        assert_eq!(sa.remote_static_hex(), kb.public_hex());
        assert_eq!(sb.remote_static_hex(), ka.public_hex());
    }

    #[tokio::test]
    async fn mismatched_psk_fails_handshake() {
        let (ra, rb, _, _) = handshake_pair([1u8; 32], [2u8; 32]).await;
        assert!(
            ra.is_err() || rb.is_err(),
            "a PSK mismatch must fail the handshake"
        );
    }

    #[tokio::test]
    async fn frames_round_trip_including_multichunk() {
        let psk = [9u8; 32];
        let (a, b) = tokio::io::duplex(1024 * 1024);
        let ka = NodeKeypair::generate().unwrap();
        let kb = NodeKeypair::generate().unwrap();
        let (ra, rb) = tokio::join!(
            Session::initiate(a, &psk, &ka),
            Session::respond(b, &psk, &kb),
        );
        let mut sa = ra.unwrap();
        let mut sb = rb.unwrap();

        // small message A->B
        let (_, got) = tokio::join!(sa.send(b"hello team"), sb.recv());
        assert_eq!(got.unwrap(), b"hello team");
        // empty message B->A
        let (_, got) = tokio::join!(sb.send(b""), sa.recv());
        assert_eq!(got.unwrap(), Vec::<u8>::new());
        // large multi-chunk message A->B (> one Noise frame)
        let big = vec![0xABu8; 200_000];
        let (_, got) = tokio::join!(sa.send(&big), sb.recv());
        assert_eq!(got.unwrap(), big);
    }
}
