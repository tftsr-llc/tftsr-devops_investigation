// Copyright (c) 2025 Shaun Arman
// MIT License - see LICENSE file for details

//! Offload configuration + worker state, persisted in the SQLCipher-encrypted
//! local DB (`audit_offload` singleton, migration 048). The customer PG password
//! is additionally AES-256-GCM-encrypted at rest via
//! [`crate::integrations::auth::encrypt_token`].

use anyhow::Result;
use rusqlite::{Connection, OptionalExtension};

use crate::integrations::auth::{decrypt_token, encrypt_token};

/// Runtime offload configuration (plaintext password, in memory only).
///
/// `Debug` is implemented manually (never derived) to redact `password` --
/// matches `SshTunnelConfig`'s redaction pattern in `remote/ssh_tunnel.rs`.
/// Use [`Self::redacted_target`] for a log/UI-safe summary of everything
/// else.
#[derive(Clone, PartialEq, Eq)]
pub struct OffloadSettings {
    pub enabled: bool,
    pub host: String,
    pub port: u16,
    pub dbname: String,
    pub username: String,
    pub password: String,
    pub require_tls: bool,
    pub offload_audit: bool,
    pub offload_issues: bool,
    pub schema_name: String,
}

impl std::fmt::Debug for OffloadSettings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OffloadSettings")
            .field("enabled", &self.enabled)
            .field("host", &self.host)
            .field("port", &self.port)
            .field("dbname", &self.dbname)
            .field("username", &self.username)
            .field("password", &"<redacted>")
            .field("require_tls", &self.require_tls)
            .field("offload_audit", &self.offload_audit)
            .field("offload_issues", &self.offload_issues)
            .field("schema_name", &self.schema_name)
            .finish()
    }
}

impl OffloadSettings {
    /// A log/UI-safe description of the target (never includes the password).
    pub fn redacted_target(&self) -> String {
        format!(
            "{}@{}:{}/{} (tls={})",
            self.username, self.host, self.port, self.dbname, self.require_tls
        )
    }

    pub fn is_configured(&self) -> bool {
        !self.host.is_empty() && !self.dbname.is_empty() && !self.username.is_empty()
    }
}

/// Which high-water mark.
#[derive(Clone, Copy)]
pub enum Hw {
    Audit,
    Issues,
}

impl Hw {
    fn col(self) -> &'static str {
        match self {
            Hw::Audit => "high_water_audit",
            Hw::Issues => "high_water_issues",
        }
    }
}

fn ensure_row(conn: &Connection) -> Result<()> {
    conn.execute(
        "INSERT INTO audit_offload (id) VALUES (1) ON CONFLICT(id) DO NOTHING",
        [],
    )?;
    Ok(())
}

/// Load the offload settings (decrypting the password). `None` if never configured.
pub fn load(conn: &Connection) -> Result<Option<OffloadSettings>> {
    let row = conn
        .query_row(
            "SELECT enabled, host, port, dbname, username, password_encrypted, require_tls, \
                    offload_audit, offload_issues, schema_name \
             FROM audit_offload WHERE id = 1",
            [],
            |r| {
                Ok((
                    r.get::<_, i64>(0)? != 0,
                    r.get::<_, String>(1)?,
                    r.get::<_, i64>(2)? as u16,
                    r.get::<_, String>(3)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, String>(5)?,
                    r.get::<_, i64>(6)? != 0,
                    r.get::<_, i64>(7)? != 0,
                    r.get::<_, i64>(8)? != 0,
                    r.get::<_, String>(9)?,
                ))
            },
        )
        .optional()?;
    let Some((enabled, host, port, dbname, username, pw_enc, tls, oa, oi, schema)) = row else {
        return Ok(None);
    };
    let password = if pw_enc.is_empty() {
        String::new()
    } else {
        decrypt_token(&pw_enc).map_err(|e| anyhow::anyhow!(e))?
    };
    Ok(Some(OffloadSettings {
        enabled,
        host,
        port,
        dbname,
        username,
        password,
        require_tls: tls,
        offload_audit: oa,
        offload_issues: oi,
        schema_name: schema,
    }))
}

/// Save the connection settings (encrypting the password). Changing the target
/// resets `schema_ready` so the schema is re-ensured on the new server.
pub fn save(conn: &Connection, s: &OffloadSettings) -> Result<()> {
    ensure_row(conn)?;
    let pw_enc = if s.password.is_empty() {
        String::new()
    } else {
        encrypt_token(&s.password).map_err(|e| anyhow::anyhow!(e))?
    };
    conn.execute(
        "UPDATE audit_offload SET enabled=?1, host=?2, port=?3, dbname=?4, username=?5, \
            password_encrypted=?6, require_tls=?7, offload_audit=?8, offload_issues=?9, \
            schema_name=?10, schema_ready=0, updated_at=datetime('now') WHERE id=1",
        rusqlite::params![
            s.enabled as i64,
            s.host,
            s.port as i64,
            s.dbname,
            s.username,
            pw_enc,
            s.require_tls as i64,
            s.offload_audit as i64,
            s.offload_issues as i64,
            s.schema_name,
        ],
    )?;
    Ok(())
}

pub fn set_enabled(conn: &Connection, enabled: bool) -> Result<()> {
    ensure_row(conn)?;
    conn.execute(
        "UPDATE audit_offload SET enabled=?1, updated_at=datetime('now') WHERE id=1",
        [enabled as i64],
    )?;
    Ok(())
}

pub fn get_high_water(conn: &Connection, hw: Hw) -> Result<String> {
    ensure_row(conn)?;
    let v: String = conn.query_row(
        &format!("SELECT {} FROM audit_offload WHERE id=1", hw.col()),
        [],
        |r| r.get(0),
    )?;
    Ok(v)
}

pub fn set_high_water(conn: &Connection, hw: Hw, value: &str) -> Result<()> {
    conn.execute(
        &format!(
            "UPDATE audit_offload SET {}=?1, updated_at=datetime('now') WHERE id=1",
            hw.col()
        ),
        [value],
    )?;
    Ok(())
}

pub fn is_schema_ready(conn: &Connection) -> Result<bool> {
    ensure_row(conn)?;
    let v: i64 = conn.query_row(
        "SELECT schema_ready FROM audit_offload WHERE id=1",
        [],
        |r| r.get(0),
    )?;
    Ok(v != 0)
}

pub fn set_schema_ready(conn: &Connection, ready: bool) -> Result<()> {
    conn.execute(
        "UPDATE audit_offload SET schema_ready=?1 WHERE id=1",
        [ready as i64],
    )?;
    Ok(())
}

pub fn get_origin_fingerprint(conn: &Connection) -> Result<String> {
    ensure_row(conn)?;
    let v: String = conn.query_row(
        "SELECT origin_fingerprint FROM audit_offload WHERE id=1",
        [],
        |r| r.get(0),
    )?;
    Ok(v)
}

pub fn set_origin_fingerprint(conn: &Connection, fp: &str) -> Result<()> {
    conn.execute(
        "UPDATE audit_offload SET origin_fingerprint=?1 WHERE id=1",
        [fp],
    )?;
    Ok(())
}

/// Record the outcome of an offload attempt: clears the error + stamps success,
/// or records the error string.
pub fn record_outcome(conn: &Connection, error: Option<&str>) -> Result<()> {
    match error {
        None => conn.execute(
            "UPDATE audit_offload SET last_error='', last_success_at=datetime('now') WHERE id=1",
            [],
        )?,
        Some(msg) => conn.execute("UPDATE audit_offload SET last_error=?1 WHERE id=1", [msg])?,
    };
    Ok(())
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

    fn sample() -> OffloadSettings {
        OffloadSettings {
            enabled: true,
            host: "pg.acme.internal".into(),
            port: 5432,
            dbname: "compliance".into(),
            username: "trcaa_writer".into(),
            password: "s3cr#t/pw".into(),
            require_tls: true,
            offload_audit: true,
            offload_issues: true,
            schema_name: "trcaa_offload".into(),
        }
    }

    #[test]
    fn save_load_round_trips_and_encrypts_password() {
        let c = db();
        assert_eq!(load(&c).unwrap(), None);
        let s = sample();
        save(&c, &s).unwrap();
        let loaded = load(&c).unwrap().unwrap();
        assert_eq!(loaded, s);
        // Password is stored encrypted, not in the clear.
        let stored: String = c
            .query_row(
                "SELECT password_encrypted FROM audit_offload WHERE id=1",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert!(!stored.is_empty());
        assert_ne!(stored, "s3cr#t/pw");
    }

    #[test]
    fn saving_resets_schema_ready() {
        let c = db();
        save(&c, &sample()).unwrap();
        set_schema_ready(&c, true).unwrap();
        assert!(is_schema_ready(&c).unwrap());
        save(&c, &sample()).unwrap();
        assert!(
            !is_schema_ready(&c).unwrap(),
            "changing target re-ensures schema"
        );
    }

    #[test]
    fn high_water_and_outcome_state() {
        let c = db();
        assert_eq!(get_high_water(&c, Hw::Audit).unwrap(), "");
        set_high_water(&c, Hw::Audit, "hash-9").unwrap();
        assert_eq!(get_high_water(&c, Hw::Audit).unwrap(), "hash-9");
        assert_eq!(get_high_water(&c, Hw::Issues).unwrap(), "");

        record_outcome(&c, Some("connection refused")).unwrap();
        let err: String = c
            .query_row("SELECT last_error FROM audit_offload WHERE id=1", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(err, "connection refused");
        record_outcome(&c, None).unwrap();
        let (err, ok): (String, String) = c
            .query_row(
                "SELECT last_error, last_success_at FROM audit_offload WHERE id=1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(err, "");
        assert!(!ok.is_empty());
    }

    #[test]
    fn redacted_target_hides_password() {
        let s = sample();
        let t = s.redacted_target();
        assert!(t.contains("pg.acme.internal"));
        assert!(!t.contains("s3cr#t"));
    }

    #[test]
    fn offload_settings_debug_redacts_password() {
        let s = sample();
        let rendered = format!("{s:?}");
        assert!(!rendered.contains("s3cr#t"));
        assert!(rendered.contains("<redacted>"));
        assert!(rendered.contains("pg.acme.internal"));
    }
}
