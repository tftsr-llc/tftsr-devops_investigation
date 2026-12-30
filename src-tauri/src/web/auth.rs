//! Single shared password, exchanged for a random bearer token.

use rand::RngCore;
use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::Mutex;
use std::time::{Duration, Instant};

const MIN_PASSWORD: usize = 8;
const MAX_FAILURES: usize = 10;
const WINDOW: Duration = Duration::from_secs(300);
const MAX_SESSIONS: usize = 100;
const SESSION_LIFE: Duration = Duration::from_secs(12 * 60 * 60);
/// Bounds the failure table against a client cycling through addresses.
const MAX_TRACKED: usize = 1024;

pub struct Auth {
    password: [u8; 32],
    sessions: Mutex<HashMap<String, Instant>>,
    /// Recent failures per client address, so one client cannot lock out others.
    failures: Mutex<HashMap<Option<IpAddr>, Vec<Instant>>>,
}

fn digest(value: &str) -> [u8; 32] {
    use sha2::{Digest, Sha256};
    Sha256::digest(value.as_bytes()).into()
}

impl Auth {
    pub fn new(password: &str) -> Result<Self, String> {
        if password.len() < MIN_PASSWORD {
            return Err(format!(
                "The web password needs at least {MIN_PASSWORD} characters"
            ));
        }
        Ok(Self {
            password: digest(password),
            sessions: Mutex::default(),
            failures: Mutex::default(),
        })
    }

    pub fn login(&self, client: Option<IpAddr>, password: &str) -> Result<String, String> {
        let mut table = self.failures.lock().map_err(|e| e.to_string())?;
        table.retain(|_, times| {
            times.retain(|at| at.elapsed() < WINDOW);
            !times.is_empty()
        });
        // Full: forget the address that failed longest ago rather than refuse
        // newcomers, which would let a flood of addresses shut out the owner.
        if table.len() >= MAX_TRACKED && !table.contains_key(&client) {
            let stale = table.iter().min_by_key(|(_, times)| times.last().copied());
            if let Some(stale) = stale.map(|(address, _)| *address) {
                table.remove(&stale);
            }
        }
        let failures = table.entry(client).or_default();
        if failures.len() >= MAX_FAILURES {
            return Err("Too many failed sign-ins. Try again in a few minutes.".into());
        }
        // Digests are compared without an early exit, so timing reveals nothing.
        let diff = digest(password)
            .iter()
            .zip(self.password.iter())
            .fold(0u8, |acc, (a, b)| acc | (a ^ b));
        if diff != 0 {
            failures.push(Instant::now());
            return Err("Wrong password".into());
        }
        let mut bytes = [0u8; 32];
        rand::rng().fill_bytes(&mut bytes);
        let token: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
        let mut sessions = self.sessions.lock().map_err(|e| e.to_string())?;
        sessions.retain(|_, created| created.elapsed() < SESSION_LIFE);
        if sessions.len() >= MAX_SESSIONS {
            let oldest = sessions.iter().min_by_key(|(_, at)| **at);
            if let Some(oldest) = oldest.map(|(token, _)| token.clone()) {
                sessions.remove(&oldest);
            }
        }
        sessions.insert(token.clone(), Instant::now());
        Ok(token)
    }

    pub fn is_valid(&self, token: &str) -> bool {
        self.sessions
            .lock()
            .is_ok_and(|s| s.get(token).is_some_and(|at| at.elapsed() < SESSION_LIFE))
    }

    pub fn logout(&self, token: &str) {
        if let Ok(mut s) = self.sessions.lock() {
            s.remove(token);
        }
    }
}
