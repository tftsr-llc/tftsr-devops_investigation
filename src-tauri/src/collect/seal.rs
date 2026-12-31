//! Archives at rest: AES-256-GCM in pieces, so a large one (a memory image
//! later) is never held whole. Each piece's number is in its nonce and the
//! last piece is marked, so reordering, cutting and appending are all caught.

use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{Aes256Gcm, Nonce};
use rand::RngCore;
use std::io::{Read, Write};

const MAGIC: &[u8; 8] = b"TRCAAEV1";
const PIECE: usize = 1024 * 1024;
const TAG: usize = 16;

fn nonce(prefix: &[u8; 8], number: u32) -> [u8; 12] {
    let mut nonce = [0u8; 12];
    nonce[..8].copy_from_slice(prefix);
    nonce[8..].copy_from_slice(&number.to_be_bytes());
    nonce
}

/// Fill `buffer` as far as the input allows.
fn fill(input: &mut impl Read, buffer: &mut [u8]) -> Result<usize, String> {
    let mut filled = 0;
    while filled < buffer.len() {
        match input.read(&mut buffer[filled..]) {
            Ok(0) => break,
            Ok(n) => filled += n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => return Err(format!("Could not read the archive: {e}")),
        }
    }
    Ok(filled)
}

fn put(out: &mut impl Write, bytes: &[u8]) -> Result<(), String> {
    out.write_all(bytes)
        .map_err(|e| format!("Could not write the archive: {e}"))
}

pub fn seal(input: &mut impl Read, out: &mut impl Write, key: &[u8; 32]) -> Result<(), String> {
    let cipher = Aes256Gcm::new(key.into());
    let mut prefix = [0u8; 8];
    rand::rng().fill_bytes(&mut prefix);
    put(out, MAGIC)?;
    put(out, &prefix)?;
    // One piece is read ahead to know which is the last.
    let mut current = vec![0u8; PIECE];
    let mut next = vec![0u8; PIECE];
    let mut filled = fill(input, &mut current)?;
    for number in 0..u32::MAX {
        let ahead = if filled == PIECE {
            fill(input, &mut next)?
        } else {
            0
        };
        let last = ahead == 0;
        let piece = cipher
            .encrypt(
                Nonce::from_slice(&nonce(&prefix, number)),
                Payload {
                    msg: &current[..filled],
                    aad: &[u8::from(last)],
                },
            )
            .map_err(|_| "Could not encrypt the archive".to_string())?;
        put(out, &(piece.len() as u32).to_be_bytes())?;
        put(out, &piece)?;
        if last {
            return Ok(());
        }
        std::mem::swap(&mut current, &mut next);
        filled = ahead;
    }
    Err("The archive is too large".to_string())
}

pub fn open(input: &mut impl Read, out: &mut impl Write, key: &[u8; 32]) -> Result<(), String> {
    let damaged = || "The stored archive is damaged or was changed".to_string();
    let cipher = Aes256Gcm::new(key.into());
    let mut head = [0u8; 16];
    if fill(input, &mut head)? != head.len() || &head[..8] != MAGIC {
        return Err(damaged());
    }
    let prefix: [u8; 8] = head[8..].try_into().map_err(|_| damaged())?;
    for number in 0..u32::MAX {
        let mut length = [0u8; 4];
        if fill(input, &mut length)? != length.len() {
            return Err(damaged());
        }
        let length = u32::from_be_bytes(length) as usize;
        if !(TAG..=PIECE + TAG).contains(&length) {
            return Err(damaged());
        }
        let mut sealed = vec![0u8; length];
        if fill(input, &mut sealed)? != length {
            return Err(damaged());
        }
        let nonce = nonce(&prefix, number);
        let open_as = |last: u8| {
            cipher
                .decrypt(
                    Nonce::from_slice(&nonce),
                    Payload {
                        msg: &sealed,
                        aad: &[last],
                    },
                )
                .ok()
        };
        if let Some(plain) = open_as(1) {
            put(out, &plain)?;
            return match fill(input, &mut [0u8; 1])? {
                0 => Ok(()),
                _ => Err(damaged()),
            };
        }
        put(out, &open_as(0).ok_or_else(damaged)?)?;
    }
    Err(damaged())
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: [u8; 32] = [7; 32];

    fn sealed(plain: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        seal(&mut &plain[..], &mut out, &KEY).unwrap();
        out
    }

    fn opened(data: &[u8], key: &[u8; 32]) -> Result<Vec<u8>, String> {
        let mut out = Vec::new();
        open(&mut &data[..], &mut out, key).map(|()| out)
    }

    #[test]
    fn what_is_sealed_opens_again_at_every_size_around_a_piece() {
        for size in [0, 1, PIECE - 1, PIECE, PIECE + 1, 2 * PIECE] {
            let plain: Vec<u8> = (0..size).map(|i| (i % 251) as u8).collect();
            assert_eq!(opened(&sealed(&plain), &KEY).unwrap(), plain, "{size}");
        }
    }

    #[test]
    fn the_stored_form_hides_the_content_and_differs_each_time() {
        let first = sealed(b"root:x:0:0 password");
        assert!(!first.windows(8).any(|w| w == b"password"));
        assert_ne!(first, sealed(b"root:x:0:0 password"));
    }

    #[test]
    fn a_wrong_key_or_any_change_is_refused() {
        let data = sealed(&vec![1; PIECE + 10]);
        assert!(opened(&data, &[8; 32]).is_err());
        let mut flipped = data.clone();
        flipped[40] ^= 1;
        assert!(opened(&flipped, &KEY).is_err());
        // Cut after the first whole piece, and at any other place.
        let first_piece_end = 8 + 8 + 4 + PIECE + 16;
        for length in [0, 10, first_piece_end, data.len() - 1] {
            assert!(opened(&data[..length], &KEY).is_err(), "{length}");
        }
        let mut longer = data.clone();
        longer.push(0);
        assert!(opened(&longer, &KEY).is_err());
    }
}
