// Copyright (c) 2025 Shaun Arman
// MIT License - see LICENSE file for details

//! Optional, app-wide SSH jump/bastion host configuration, persisted in the
//! SQLCipher-encrypted local DB (`jump_server` singleton, migration 049).
//!
//! This mirrors [`crate::audit_offload::config`]'s pattern: a singleton row
//! (`id = 1`), secrets AES-256-GCM-encrypted at rest via
//! [`crate::integrations::auth::encrypt_token`]/`decrypt_token`, never stored
//! in the plaintext `AppSettings` JSON file.
//!
//! When configured and enabled, any SSH tunnel elsewhere in the app (DB SSH
//! tunnels, RDP/VNC SSH tunnels) may opt in to routing through this host
//! first: local -> jump server -> tunnel's own SSH host -> target. See
//! [`crate::remote::ssh_tunnel::SshTunnel::connect_via`] for the transport
//! chaining implementation.

use anyhow::Result;
use rusqlite::{Connection, OptionalExtension};

use crate::integrations::auth::{decrypt_token, encrypt_token};

/// Runtime jump server configuration (secrets decrypted, in memory only).
///
/// `Debug` is implemented manually to redact secret material, mirroring
/// [`crate::remote::ssh_tunnel::SshTunnelConfig`]'s pattern -- credentials
/// must never be exposed via `{:?}` logging.
#[derive(Clone, PartialEq, Eq)]
pub struct JumpServerConfig {
    pub enabled: bool,
    pub hostname: String,
    pub port: u16,
    pub username: String,
    pub password: Option<String>,
    pub private_key_path: Option<String>,
    pub private_key_data: Option<String>,
    pub key_passphrase: Option<String>,
}

impl std::fmt::Debug for JumpServerConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let redacted = |opt: &Option<String>| match opt {
            Some(_) => "Some(<redacted>)",
            None => "None",
        };
        f.debug_struct("JumpServerConfig")
            .field("enabled", &self.enabled)
            .field("hostname", &self.hostname)
            .field("port", &self.port)
            .field("username", &self.username)
            .field("password", &redacted(&self.password))
            .field("private_key_path", &self.private_key_path)
            .field("private_key_data", &redacted(&self.private_key_data))
            .field("key_passphrase", &redacted(&self.key_passphrase))
            .finish()
    }
}

impl JumpServerConfig {
    /// A jump server is usable once it has enough to attempt a connection.
    pub fn is_configured(&self) -> bool {
        !self.hostname.is_empty() && !self.username.is_empty()
    }

    /// Convert to the same shape [`crate::remote::ssh_tunnel::SshTunnelConfig`]
    /// uses, so the jump hop and the tunnel's own SSH session share one
    /// connect/auth implementation.
    pub fn to_ssh_tunnel_config(&self) -> crate::remote::ssh_tunnel::SshTunnelConfig {
        crate::remote::ssh_tunnel::SshTunnelConfig {
            hostname: self.hostname.clone(),
            port: self.port,
            username: self.username.clone(),
            password: self.password.clone(),
            private_key_path: self.private_key_path.clone(),
            private_key_data: self.private_key_data.clone(),
            key_passphrase: self.key_passphrase.clone(),
        }
    }
}

/// Decide whether an SSH tunnel opt-in flag (`use_global_jump_server` from
/// `EstablishDbSshTunnelParams`, or the persisted `use_global_jump_server`
/// column on `database_connections`/`remote_connections`) should actually
/// route through the global jump server.
///
/// Pure branching logic, deliberately separated from any I/O so it can be
/// unit-tested without a database or network:
/// - `Some(false)` -> never use the jump server, even if one is configured.
/// - `Some(true)` -> use it, but only if it's actually configured+enabled
///   (a `true` opt-in with no usable jump server is a no-op, not an error).
/// - `None` (caller expressed no preference) -> defaults to "on" when a
///   jump server exists and is enabled, "off" otherwise, so newly-added
///   opt-in call sites get jump-server routing for free once an admin sets
///   one up, without a separate migration step.
///
/// `jump_server_available` is `is_configured() && enabled` computed by the
/// caller (kept as a plain bool here to avoid pulling `JumpServerConfig`
/// into every test case).
pub fn should_use_jump_server(opt_in: Option<bool>, jump_server_available: bool) -> bool {
    match opt_in {
        Some(false) => false,
        Some(true) => jump_server_available,
        None => jump_server_available,
    }
}

fn ensure_row(conn: &Connection) -> Result<()> {
    conn.execute(
        "INSERT INTO jump_server (id) VALUES (1) ON CONFLICT(id) DO NOTHING",
        [],
    )?;
    Ok(())
}

/// Load the jump server config (decrypting secrets). `None` if never configured
/// (no row, or row still at all-defaults with an empty hostname).
pub fn load(conn: &Connection) -> Result<Option<JumpServerConfig>> {
    let row = conn
        .query_row(
            "SELECT enabled, hostname, port, username, password_encrypted, \
                    private_key_path, private_key_data_encrypted, key_passphrase_encrypted \
             FROM jump_server WHERE id = 1",
            [],
            |r| {
                Ok((
                    r.get::<_, i64>(0)? != 0,
                    r.get::<_, String>(1)?,
                    r.get::<_, i64>(2)? as u16,
                    r.get::<_, String>(3)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, String>(5)?,
                    r.get::<_, String>(6)?,
                    r.get::<_, String>(7)?,
                ))
            },
        )
        .optional()?;
    let Some((enabled, hostname, port, username, pw_enc, key_path, key_data_enc, passphrase_enc)) =
        row
    else {
        return Ok(None);
    };
    if hostname.is_empty() {
        // Row exists (e.g. created by ensure_row for a different write) but
        // was never actually configured.
        return Ok(None);
    }
    let decrypt_opt = |enc: String| -> Result<Option<String>> {
        if enc.is_empty() {
            Ok(None)
        } else {
            Ok(Some(decrypt_token(&enc).map_err(|e| anyhow::anyhow!(e))?))
        }
    };
    Ok(Some(JumpServerConfig {
        enabled,
        hostname,
        port,
        username,
        password: decrypt_opt(pw_enc)?,
        private_key_path: if key_path.is_empty() {
            None
        } else {
            Some(key_path)
        },
        private_key_data: decrypt_opt(key_data_enc)?,
        key_passphrase: decrypt_opt(passphrase_enc)?,
    }))
}

/// Save the jump server config (encrypting secrets).
pub fn save(conn: &Connection, s: &JumpServerConfig) -> Result<()> {
    ensure_row(conn)?;
    let encrypt_opt = |opt: &Option<String>| -> Result<String> {
        match opt {
            Some(v) if !v.is_empty() => encrypt_token(v).map_err(|e| anyhow::anyhow!(e)),
            _ => Ok(String::new()),
        }
    };
    let pw_enc = encrypt_opt(&s.password)?;
    let key_data_enc = encrypt_opt(&s.private_key_data)?;
    let passphrase_enc = encrypt_opt(&s.key_passphrase)?;
    conn.execute(
        "UPDATE jump_server SET enabled=?1, hostname=?2, port=?3, username=?4, \
            password_encrypted=?5, private_key_path=?6, private_key_data_encrypted=?7, \
            key_passphrase_encrypted=?8, updated_at=datetime('now') WHERE id=1",
        rusqlite::params![
            s.enabled as i64,
            s.hostname,
            s.port as i64,
            s.username,
            pw_enc,
            s.private_key_path.clone().unwrap_or_default(),
            key_data_enc,
            passphrase_enc,
        ],
    )?;
    Ok(())
}

pub fn set_enabled(conn: &Connection, enabled: bool) -> Result<()> {
    ensure_row(conn)?;
    conn.execute(
        "UPDATE jump_server SET enabled=?1, updated_at=datetime('now') WHERE id=1",
        [enabled as i64],
    )?;
    Ok(())
}

/// Wire-shape input for saving jump server config from the frontend
/// (`save_jump_server_config` Tauri command). Secret fields use
/// "unchanged unless specified" sentinel semantics so the UI never has to
/// round-trip a previously-saved secret back through the IPC boundary just
/// to leave it alone:
///
/// - `None` -> keep whatever is already stored (the user didn't touch this
///   field, e.g. it was left blank in a masked/write-only input).
/// - `Some(v)` where `v.is_empty()` -> explicitly clear the stored secret.
/// - `Some(v)` non-empty -> set/replace the stored secret with `v`.
///
/// `hostname`/`port`/`username`/`enabled`/`private_key_path` are not secret
/// material, so they always overwrite directly (no sentinel needed).
///
/// `Debug` is implemented manually (never derived) to redact secret
/// material, matching [`JumpServerConfig`]'s pattern -- this type carries
/// the same plaintext secrets straight off the IPC boundary before
/// `merge_secrets`/`save` ever touch them, so an accidental `{:?}` (e.g. in
/// a `tracing::debug!` of the raw command params) must never leak them.
#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct JumpServerSaveInput {
    pub enabled: bool,
    pub hostname: String,
    pub port: u16,
    pub username: String,
    pub password: Option<String>,
    pub private_key_path: Option<String>,
    pub private_key_data: Option<String>,
    pub key_passphrase: Option<String>,
}

impl std::fmt::Debug for JumpServerSaveInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let redacted = |opt: &Option<String>| match opt {
            Some(_) => "Some(<redacted>)",
            None => "None",
        };
        f.debug_struct("JumpServerSaveInput")
            .field("enabled", &self.enabled)
            .field("hostname", &self.hostname)
            .field("port", &self.port)
            .field("username", &self.username)
            .field("password", &redacted(&self.password))
            .field("private_key_path", &self.private_key_path)
            .field("private_key_data", &redacted(&self.private_key_data))
            .field("key_passphrase", &redacted(&self.key_passphrase))
            .finish()
    }
}

/// Apply [`JumpServerSaveInput`]'s "unchanged unless specified" sentinel
/// semantics against the currently-stored config (if any), producing the
/// full [`JumpServerConfig`] that should actually be persisted. Pure
/// function (no DB access) so the merge logic is unit-testable without a
/// database fixture.
pub fn merge_secrets(
    existing: Option<&JumpServerConfig>,
    incoming: JumpServerSaveInput,
) -> JumpServerConfig {
    let resolve_secret = |incoming: Option<String>, existing: Option<&String>| -> Option<String> {
        match incoming {
            None => existing.cloned(),
            Some(v) if v.is_empty() => None,
            Some(v) => Some(v),
        }
    };
    JumpServerConfig {
        enabled: incoming.enabled,
        hostname: incoming.hostname,
        port: incoming.port,
        username: incoming.username,
        password: resolve_secret(
            incoming.password,
            existing.and_then(|e| e.password.as_ref()),
        ),
        // Not a secret -- always overwrite directly, same as hostname/username.
        private_key_path: incoming.private_key_path,
        private_key_data: resolve_secret(
            incoming.private_key_data,
            existing.and_then(|e| e.private_key_data.as_ref()),
        ),
        key_passphrase: resolve_secret(
            incoming.key_passphrase,
            existing.and_then(|e| e.key_passphrase.as_ref()),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::migrations::run_migrations;

    fn db() -> Connection {
        let c = Connection::open_in_memory().unwrap();
        run_migrations(&c).unwrap();
        c
    }

    fn sample() -> JumpServerConfig {
        JumpServerConfig {
            enabled: true,
            hostname: "bastion.acme.internal".into(),
            port: 22,
            username: "jumpuser".into(),
            password: Some("s3cr#t/pw".into()),
            private_key_path: None,
            private_key_data: None,
            key_passphrase: None,
        }
    }

    #[test]
    fn load_returns_none_when_never_configured() {
        let c = db();
        assert_eq!(load(&c).unwrap(), None);
    }

    #[test]
    fn save_load_round_trips_and_encrypts_password() {
        let c = db();
        let s = sample();
        save(&c, &s).unwrap();
        let loaded = load(&c).unwrap().unwrap();
        assert_eq!(loaded, s);

        let stored: String = c
            .query_row(
                "SELECT password_encrypted FROM jump_server WHERE id=1",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert!(!stored.is_empty());
        assert_ne!(stored, "s3cr#t/pw");
    }

    #[test]
    fn save_load_round_trips_key_data_and_passphrase() {
        let c = db();
        let s = JumpServerConfig {
            enabled: true,
            hostname: "bastion.acme.internal".into(),
            port: 2222,
            username: "jumpuser".into(),
            password: None,
            private_key_path: Some("/home/user/.ssh/id_ed25519".into()),
            private_key_data: Some(
                "-----BEGIN OPENSSH PRIVATE KEY-----\nfake\n-----END OPENSSH PRIVATE KEY-----"
                    .into(),
            ),
            key_passphrase: Some("key-pass".into()),
        };
        save(&c, &s).unwrap();
        let loaded = load(&c).unwrap().unwrap();
        assert_eq!(loaded, s);

        let (key_data_enc, passphrase_enc): (String, String) = c
            .query_row(
                "SELECT private_key_data_encrypted, key_passphrase_encrypted FROM jump_server WHERE id=1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert!(!key_data_enc.contains("BEGIN OPENSSH PRIVATE KEY"));
        assert!(!passphrase_enc.contains("key-pass"));
    }

    #[test]
    fn set_enabled_toggles_without_touching_other_fields() {
        let c = db();
        save(&c, &sample()).unwrap();
        set_enabled(&c, false).unwrap();
        let loaded = load(&c).unwrap().unwrap();
        assert!(!loaded.enabled);
        assert_eq!(loaded.hostname, "bastion.acme.internal");
    }

    #[test]
    fn is_configured_requires_hostname_and_username() {
        let mut s = sample();
        assert!(s.is_configured());
        s.hostname.clear();
        assert!(!s.is_configured());
    }

    #[test]
    fn debug_redacts_secrets() {
        let s = sample();
        let rendered = format!("{s:?}");
        assert!(!rendered.contains("s3cr#t"));
        assert!(rendered.contains("<redacted>"));
        assert!(rendered.contains("bastion.acme.internal"));
    }

    #[test]
    fn to_ssh_tunnel_config_maps_all_fields() {
        let s = sample();
        let tunnel_cfg = s.to_ssh_tunnel_config();
        assert_eq!(tunnel_cfg.hostname, s.hostname);
        assert_eq!(tunnel_cfg.port, s.port);
        assert_eq!(tunnel_cfg.username, s.username);
        assert_eq!(tunnel_cfg.password, s.password);
    }

    fn save_input(overrides: impl FnOnce(&mut JumpServerSaveInput)) -> JumpServerSaveInput {
        let mut input = JumpServerSaveInput {
            enabled: true,
            hostname: "bastion.acme.internal".into(),
            port: 22,
            username: "jumpuser".into(),
            password: None,
            private_key_path: None,
            private_key_data: None,
            key_passphrase: None,
        };
        overrides(&mut input);
        input
    }

    #[test]
    fn merge_secrets_with_no_existing_config_uses_incoming_values_as_is() {
        let incoming = save_input(|i| i.password = Some("new-pw".into()));
        let merged = merge_secrets(None, incoming);
        assert_eq!(merged.password, Some("new-pw".into()));
    }

    #[test]
    fn merge_secrets_none_secret_field_preserves_existing_secret() {
        let existing = sample(); // password = Some("s3cr#t/pw")
        let incoming = save_input(|i| i.password = None);
        let merged = merge_secrets(Some(&existing), incoming);
        assert_eq!(merged.password, existing.password);
    }

    #[test]
    fn merge_secrets_empty_string_secret_field_clears_existing_secret() {
        let existing = sample();
        let incoming = save_input(|i| i.password = Some(String::new()));
        let merged = merge_secrets(Some(&existing), incoming);
        assert_eq!(merged.password, None);
    }

    #[test]
    fn merge_secrets_non_empty_secret_field_replaces_existing_secret() {
        let existing = sample();
        let incoming = save_input(|i| i.password = Some("rotated-pw".into()));
        let merged = merge_secrets(Some(&existing), incoming);
        assert_eq!(merged.password, Some("rotated-pw".into()));
    }

    #[test]
    fn merge_secrets_always_overwrites_non_secret_fields() {
        let existing = sample();
        let incoming = save_input(|i| {
            i.hostname = "new-bastion.internal".into();
            i.port = 2200;
            i.username = "newuser".into();
            i.enabled = false;
        });
        let merged = merge_secrets(Some(&existing), incoming);
        assert_eq!(merged.hostname, "new-bastion.internal");
        assert_eq!(merged.port, 2200);
        assert_eq!(merged.username, "newuser");
        assert!(!merged.enabled);
    }

    #[test]
    fn merge_secrets_independently_resolves_each_secret_field() {
        let mut existing = sample();
        existing.private_key_data = Some("existing-key-data".into());
        existing.key_passphrase = Some("existing-passphrase".into());

        // Only rotate the passphrase; leave password and key data untouched.
        let incoming = save_input(|i| i.key_passphrase = Some("rotated-passphrase".into()));
        let merged = merge_secrets(Some(&existing), incoming);

        assert_eq!(merged.password, existing.password);
        assert_eq!(merged.private_key_data, existing.private_key_data);
        assert_eq!(merged.key_passphrase, Some("rotated-passphrase".into()));
    }

    #[test]
    fn jump_server_save_input_debug_redacts_secrets() {
        let input = save_input(|i| {
            i.password = Some("plaintext-pw".into());
            i.private_key_data = Some("plaintext-key-data".into());
            i.key_passphrase = Some("plaintext-passphrase".into());
        });
        let rendered = format!("{input:?}");
        assert!(!rendered.contains("plaintext-pw"));
        assert!(!rendered.contains("plaintext-key-data"));
        assert!(!rendered.contains("plaintext-passphrase"));
        assert!(rendered.contains("<redacted>"));
        assert!(rendered.contains("bastion.acme.internal"));
    }
}
