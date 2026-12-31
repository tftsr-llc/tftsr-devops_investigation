//! Saved targets, collection records and their encrypted archives.
//!
//! The model may not read an archive until the user has downloaded a copy;
//! `archive_for_ai` is the only way to get one for it.

use super::seal;
use super::ssh::Login;
use crate::audit::log::write_audit_event;
use crate::integrations::auth::{decrypt_token, encrypt_token};
use crate::remote::ssh_tunnel::SshTunnelConfig;
use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::io::{Read, Seek, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

/// A target as the user enters it.
#[derive(Clone, Deserialize)]
pub struct TargetInput {
    pub id: Option<String>,
    pub name: String,
    pub hostname: String,
    pub port: u16,
    pub username: String,
    pub os: String,
    pub key_path: Option<String>,
    /// Absent keeps the stored secret.
    pub secret: Option<String>,
    /// `password`, `passphrase` or `key`.
    pub secret_kind: Option<String>,
    pub jump_target_id: Option<String>,
    pub use_sudo: bool,
}

impl std::fmt::Debug for TargetInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TargetInput")
            .field("name", &self.name)
            .field("hostname", &self.hostname)
            .finish_non_exhaustive()
    }
}

/// A saved target as shown: never its secret.
#[derive(Debug, Serialize)]
pub struct Target {
    pub id: String,
    pub name: String,
    pub hostname: String,
    pub port: u16,
    pub username: String,
    pub os: String,
    pub key_path: Option<String>,
    pub has_secret: bool,
    pub secret_kind: Option<String>,
    pub jump_target_id: Option<String>,
    pub use_sudo: bool,
    pub host_key: Option<String>,
}

pub struct Connect {
    pub target: Login,
    pub jump: Option<Login>,
    pub use_sudo: bool,
}

fn db_error(e: rusqlite::Error) -> String {
    format!("Evidence storage failed: {e}")
}

fn check(conn: &Connection, input: &TargetInput) -> Result<(), String> {
    let name = input.name.trim();
    let plain = |v: &str| !v.is_empty() && !v.starts_with('-') && !v.contains(char::is_whitespace);
    if name.is_empty() || name.len() > 100 {
        return Err("Give the target a name of up to 100 characters".into());
    }
    if !plain(&input.hostname) {
        return Err("The host name is not valid".into());
    }
    if !plain(&input.username) {
        return Err("The user name is not valid".into());
    }
    if input.port == 0 {
        return Err("The port is not valid".into());
    }
    if !matches!(input.os.as_str(), "linux" | "macos") {
        return Err("Only Linux and macOS targets are supported".into());
    }
    if !matches!(
        input.secret_kind.as_deref(),
        None | Some("password" | "passphrase" | "key")
    ) {
        return Err("Unknown kind of secret".into());
    }
    if input.secret.as_deref().is_some_and(|s| !s.is_empty()) && input.secret_kind.is_none() {
        return Err("Say what kind of secret this is".into());
    }
    if let Some(jump) = &input.jump_target_id {
        let behind: Option<Option<String>> = conn
            .query_row(
                "SELECT jump_target_id FROM evidence_targets WHERE id = ?1",
                [jump],
                |r| r.get(0),
            )
            .optional()
            .map_err(db_error)?;
        // One hop: the jump host must be reached directly.
        if behind != Some(None) || input.id.as_ref() == Some(jump) {
            return Err("That cannot be used as a jump host".into());
        }
        let used: bool = conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM evidence_targets WHERE jump_target_id = ?1)",
                [input.id.as_deref()],
                |r| r.get(0),
            )
            .map_err(db_error)?;
        if used {
            return Err("This target is a jump host, so it cannot use one itself".into());
        }
    }
    Ok(())
}

pub fn save_target(conn: &Connection, input: &TargetInput) -> Result<String, String> {
    check(conn, input)?;
    let secret = input
        .secret
        .as_deref()
        .filter(|s| !s.is_empty())
        .map(encrypt_token)
        .transpose()?;
    let id = input
        .id
        .clone()
        .unwrap_or_else(|| uuid::Uuid::now_v7().to_string());
    let moved: bool = conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM evidence_targets
              WHERE id = ?1 AND (hostname <> ?2 OR port <> ?3))",
            rusqlite::params![id, input.hostname, input.port],
            |r| r.get(0),
        )
        .map_err(db_error)?;
    // A confirmed host key belongs to an address, so it goes when that changes.
    let tx = conn.unchecked_transaction().map_err(db_error)?;
    tx.execute(
        "INSERT INTO evidence_targets
           (id, name, hostname, port, username, os, key_path, encrypted_secret,
            secret_kind, jump_target_id, use_sudo)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
         ON CONFLICT(id) DO UPDATE SET
           name = ?2,
           host_key = CASE WHEN hostname = ?3 AND port = ?4 THEN host_key END,
           hostname = ?3, port = ?4, username = ?5, os = ?6, key_path = ?7,
           encrypted_secret =
             COALESCE(?8, CASE WHEN secret_kind IS ?9 AND hostname = ?3 AND port = ?4
               AND jump_target_id IS ?10 THEN encrypted_secret END),
           secret_kind = ?9, jump_target_id = ?10, use_sudo = ?11",
        rusqlite::params![
            id,
            input.name.trim(),
            input.hostname,
            input.port,
            input.username,
            input.os,
            input.key_path,
            secret,
            input.secret_kind,
            input.jump_target_id,
            input.use_sudo,
        ],
    )
    .map_err(|e| match e.sqlite_error_code() {
        Some(rusqlite::ErrorCode::ConstraintViolation) => {
            "A target with that name already exists".to_string()
        }
        _ => db_error(e),
    })?;
    // A moved jump host is a different path: what was saved for the targets
    // behind it must not be sent over it until the user enters it again.
    if moved {
        tx.execute(
            "UPDATE evidence_targets SET encrypted_secret = NULL, host_key = NULL
             WHERE jump_target_id = ?1",
            [&id],
        )
        .map_err(db_error)?;
    }
    tx.commit().map_err(db_error)?;
    Ok(id)
}

pub fn list_targets(conn: &Connection) -> Result<Vec<Target>, String> {
    let mut statement = conn
        .prepare(
            "SELECT id, name, hostname, port, username, os, key_path,
                    encrypted_secret IS NOT NULL, secret_kind, jump_target_id,
                    use_sudo, host_key
             FROM evidence_targets ORDER BY name",
        )
        .map_err(db_error)?;
    let rows = statement
        .query_map([], |r| {
            Ok(Target {
                id: r.get(0)?,
                name: r.get(1)?,
                hostname: r.get(2)?,
                port: r.get(3)?,
                username: r.get(4)?,
                os: r.get(5)?,
                key_path: r.get(6)?,
                has_secret: r.get(7)?,
                secret_kind: r.get(8)?,
                jump_target_id: r.get(9)?,
                use_sudo: r.get(10)?,
                host_key: r.get(11)?,
            })
        })
        .map_err(db_error)?;
    rows.collect::<Result<_, _>>().map_err(db_error)
}

pub fn delete_target(conn: &Connection, id: &str) -> Result<(), String> {
    conn.execute("DELETE FROM evidence_targets WHERE id = ?1", [id])
        .map_err(|e| match e.sqlite_error_code() {
            Some(rusqlite::ErrorCode::ConstraintViolation) => {
                "Other targets use this as their jump host".to_string()
            }
            _ => db_error(e),
        })?;
    Ok(())
}

/// Pin the fingerprint the user confirmed.
pub fn confirm_host_key(conn: &Connection, id: &str, fingerprint: &str) -> Result<(), String> {
    let hash = fingerprint.strip_prefix("SHA256:");
    if !hash.is_some_and(|h| {
        !h.is_empty()
            && h.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'+' || b == b'/')
    }) {
        return Err("That is not a host key fingerprint".into());
    }
    let updated = conn
        .execute(
            "UPDATE evidence_targets SET host_key = ?2 WHERE id = ?1",
            [id, fingerprint],
        )
        .map_err(db_error)?;
    if updated == 0 {
        return Err("That target no longer exists".into());
    }
    write_audit_event(
        conn,
        "evidence_host_key_confirmed",
        "evidence_target",
        id,
        fingerprint,
    )
    .map_err(|e| format!("Could not record the confirmation: {e}"))
}

/// Drop a pinned key, for a host that was rebuilt. The next test shows the new
/// one for the user to check; `known_hosts` applies again meanwhile.
pub fn forget_host_key(conn: &Connection, id: &str) -> Result<(), String> {
    let updated = conn
        .execute(
            "UPDATE evidence_targets SET host_key = NULL WHERE id = ?1",
            [id],
        )
        .map_err(db_error)?;
    if updated == 0 {
        return Err("That target no longer exists".into());
    }
    write_audit_event(
        conn,
        "evidence_host_key_forgotten",
        "evidence_target",
        id,
        "",
    )
    .map_err(|e| format!("Could not record that: {e}"))
}

type Row = (
    String,
    u16,
    String,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
    bool,
    Option<String>,
);

fn one_login(conn: &Connection, id: &str) -> Result<(Login, Option<String>, bool), String> {
    let row: Row = conn
        .query_row(
            "SELECT hostname, port, username, key_path, encrypted_secret, secret_kind,
                    jump_target_id, use_sudo, host_key
             FROM evidence_targets WHERE id = ?1",
            [id],
            |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                    r.get(6)?,
                    r.get(7)?,
                    r.get(8)?,
                ))
            },
        )
        .map_err(|_| "That target no longer exists".to_string())?;
    let (hostname, port, username, key_path, secret, kind, jump, sudo, host_key) = row;
    let secret = secret.as_deref().map(decrypt_token).transpose()?;
    let of = |wanted: &str| secret.clone().filter(|_| kind.as_deref() == Some(wanted));
    let config = SshTunnelConfig {
        hostname,
        port,
        username,
        password: of("password"),
        private_key_path: key_path,
        private_key_data: of("key"),
        key_passphrase: of("passphrase"),
    };
    Ok((Login { config, host_key }, jump, sudo))
}

impl Connect {
    /// Where a connection goes and as whom: what the user approves.
    pub fn describe(&self) -> String {
        let at = |l: &Login| {
            let c = &l.config;
            format!("{}@{}:{}", c.username, c.hostname, c.port)
        };
        let mut text = at(&self.target);
        if let Some(jump) = &self.jump {
            text.push_str(&format!(" via {}", at(jump)));
        }
        if self.use_sudo {
            text.push_str(" using sudo");
        }
        text
    }
}

/// What is needed to connect, with secrets decrypted.
pub fn login(conn: &Connection, id: &str) -> Result<Connect, String> {
    let (target, jump, use_sudo) = one_login(conn, id)?;
    let jump = jump
        .map(|j| one_login(conn, &j).map(|(l, ..)| l))
        .transpose()?;
    Ok(Connect {
        target,
        jump,
        use_sudo,
    })
}

/// A collection as shown on its issue.
#[derive(Debug, Clone, Serialize)]
pub struct Record {
    pub id: String,
    pub issue_id: String,
    pub host: String,
    pub artifacts: String,
    pub reason: String,
    pub status: String,
    pub sha256: Option<String>,
    pub size: Option<i64>,
    pub summary: Option<String>,
    pub created_at: String,
    pub downloaded_at: Option<String>,
}

const RECORD: &str = "SELECT id, issue_id, host, artifacts, reason, status, sha256, size,
    summary, created_at, downloaded_at FROM evidence_collections";

fn record(r: &rusqlite::Row) -> rusqlite::Result<Record> {
    Ok(Record {
        id: r.get(0)?,
        issue_id: r.get(1)?,
        host: r.get(2)?,
        artifacts: r.get(3)?,
        reason: r.get(4)?,
        status: r.get(5)?,
        sha256: r.get(6)?,
        size: r.get(7)?,
        summary: r.get(8)?,
        created_at: r.get(9)?,
        downloaded_at: r.get(10)?,
    })
}

pub fn collection(conn: &Connection, id: &str) -> Result<Record, String> {
    conn.query_row(&format!("{RECORD} WHERE id = ?1"), [id], record)
        .map_err(|_| "Unknown collection".to_string())
}

pub fn list_collections(conn: &Connection, issue_id: &str) -> Result<Vec<Record>, String> {
    let mut statement = conn
        .prepare(&format!("{RECORD} WHERE issue_id = ?1 ORDER BY created_at"))
        .map_err(db_error)?;
    let rows = statement.query_map([issue_id], record).map_err(db_error)?;
    rows.collect::<Result<_, _>>().map_err(db_error)
}

/// Where a collection's archive is kept. Only an id the app made can name it.
pub fn archive_path(data_dir: &Path, id: &str) -> Result<PathBuf, String> {
    let id = uuid::Uuid::parse_str(id).map_err(|_| "Unknown collection".to_string())?;
    Ok(data_dir.join("evidence").join(format!("{id}.sealed")))
}

pub fn start_collection(
    conn: &Connection,
    issue_id: &str,
    target_id: &str,
    host: &str,
    collections: &[&str],
    reason: &str,
) -> Result<String, String> {
    let id = uuid::Uuid::now_v7().to_string();
    let names = serde_json::to_string(collections).map_err(|e| e.to_string())?;
    conn.execute(
        "INSERT INTO evidence_collections
           (id, issue_id, target_id, host, artifacts, reason, status)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'running')",
        [&id, issue_id, target_id, host, &names, reason],
    )
    .map_err(db_error)?;
    Ok(id)
}

fn hash_file(path: &Path) -> Result<(String, u64), String> {
    let mut file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut hash = Sha256::new();
    let size = std::io::copy(&mut file, &mut hash).map_err(|e| e.to_string())?;
    Ok((hex::encode(hash.finalize()), size))
}

/// An archive written to the evidence folder, not yet on its record.
pub struct Sealed {
    sha256: String,
    size: u64,
}

/// Encrypt the downloaded archive. Slow for a large one: no database lock.
pub fn seal_archive(
    data_dir: &Path,
    id: &str,
    archive: &Path,
    key: &[u8; 32],
) -> Result<Sealed, String> {
    let destination = archive_path(data_dir, id)?;
    let folder = evidence_folder(data_dir)?;
    let (sha256, size) = hash_file(archive)?;
    let mut plain = std::fs::File::open(archive).map_err(|e| e.to_string())?;
    let mut sealed = tempfile::NamedTempFile::new_in(folder).map_err(|e| e.to_string())?;
    seal::seal(&mut plain, &mut sealed, key)?;
    // On disk before the record says it is complete.
    sealed
        .as_file()
        .sync_all()
        .map_err(|e| format!("Could not store the archive: {e}"))?;
    sealed
        .persist(&destination)
        .map_err(|e| format!("Could not store the archive: {e}"))?;
    Ok(Sealed { sha256, size })
}

pub fn finish_collection(
    conn: &Connection,
    data_dir: &Path,
    id: &str,
    sealed: &Sealed,
    status: &str,
    summary: &str,
) -> Result<(), String> {
    let updated = conn
        .execute(
            "UPDATE evidence_collections
             SET status = ?2, sha256 = ?3, size = ?4, summary = ?5 WHERE id = ?1",
            rusqlite::params![id, status, sealed.sha256, sealed.size as i64, summary],
        )
        .map_err(db_error);
    // A database error keeps the file: start-up can still put it on its record.
    if updated? == 0 {
        // Nothing would point at the file.
        remove_archives(&[archive_path(data_dir, id)?])?;
        return Err("The issue was deleted while its evidence was collected".into());
    }
    Ok(())
}

/// Where archives and every temporary copy of one are kept.
pub fn evidence_folder(data_dir: &Path) -> Result<PathBuf, String> {
    let folder = data_dir.join("evidence");
    crate::commands::analysis::create_private_dir(&folder).map_err(|e| e.to_string())?;
    Ok(folder)
}

const LOCK_FILE: &str = ".lock";

/// Start of the name of a copy being written for the user.
pub(crate) const EXPORT_PREFIX: &str = ".evidence-tmp-";

/// Tidy up after a crash. The returned lock must be held while the app runs:
/// it tells another instance that collections here may still be in progress,
/// and then nothing is touched.
pub fn recover(
    conn: &Connection,
    data_dir: &Path,
    key: &[u8; 32],
) -> Result<std::fs::File, String> {
    let folder = evidence_folder(data_dir)?;
    let lock = std::fs::File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(folder.join(LOCK_FILE))
        .map_err(|e| e.to_string())?;
    let alone = lock.try_lock().is_ok();
    if alone {
        // A failure is reported but must not leave us running without a lock.
        if let Err(e) = tidy(conn, data_dir, &folder, key) {
            tracing::warn!("Could not tidy interrupted evidence collections: {e}");
        }
        lock.unlock().map_err(|e| e.to_string())?;
    }
    lock.lock_shared().map_err(|e| e.to_string())?;
    Ok(lock)
}

/// Held for the life of the process: the app's setup returns before it runs.
static HELD: Mutex<Vec<std::fs::File>> = Mutex::new(Vec::new());

/// Whether collections here are protected from another instance's clean-up.
pub fn is_locked() -> bool {
    HELD.lock().is_ok_and(|held| !held.is_empty())
}

pub fn start_up(conn: &Connection, data_dir: &Path) {
    // Without the key nothing can be adopted; such files are simply kept.
    let key = crate::integrations::auth::evidence_key().unwrap_or_default();
    match recover(conn, data_dir, &key) {
        Ok(lock) => {
            if let Ok(mut held) = HELD.lock() {
                held.push(lock);
            }
        }
        Err(e) => tracing::warn!("Could not lock the evidence folder: {e}"),
    }
}

fn tidy(conn: &Connection, data_dir: &Path, folder: &Path, key: &[u8; 32]) -> Result<(), String> {
    conn.execute(
        "UPDATE evidence_collections
         SET status = 'failed', summary = '{\"error\":\"TRCAA closed during the collection\"}'
         WHERE status = 'running'",
        [],
    )
    .map_err(db_error)?;
    for entry in std::fs::read_dir(folder).map_err(|e| e.to_string())? {
        let path = entry.map_err(|e| e.to_string())?.path();
        if path.file_name().is_some_and(|n| n == LOCK_FILE) {
            continue;
        }
        let tidied = if path.extension().is_some_and(|e| e == "sealed") {
            adopt_or_remove(conn, data_dir, &path, key)
        } else {
            remove_archives(std::slice::from_ref(&path))
        };
        // One bad entry must not leave the other plain copies in place.
        if let Err(e) = tidied {
            tracing::warn!("Could not tidy {path:?}: {e}");
        }
    }
    Ok(())
}

/// A sealed archive with no record is removed. One whose record never got its
/// hash (a crash just after it was stored) is put on the record.
fn adopt_or_remove(
    conn: &Connection,
    data_dir: &Path,
    path: &Path,
    key: &[u8; 32],
) -> Result<(), String> {
    let id = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or_default();
    let hash: Option<Option<String>> = conn
        .query_row(
            "SELECT sha256 FROM evidence_collections WHERE id = ?1",
            [id],
            |r| r.get(0),
        )
        .optional()
        .map_err(db_error)?;
    match hash {
        None => remove_archives(&[path.to_path_buf()]),
        Some(Some(_)) => Ok(()),
        Some(None) => {
            let mut sealed = std::fs::File::open(path).map_err(|e| e.to_string())?;
            let folder = evidence_folder(data_dir)?;
            let mut plain = tempfile::NamedTempFile::new_in(folder).map_err(|e| e.to_string())?;
            seal::open(&mut sealed, &mut plain, key)?;
            plain.flush().map_err(|e| e.to_string())?;
            let (sha256, size) = hash_file(plain.path())?;
            conn.execute(
                "UPDATE evidence_collections
                 SET status = 'partial', sha256 = ?2, size = ?3,
                     summary = '{\"note\":\"Recovered after TRCAA closed\"}'
                 WHERE id = ?1",
                rusqlite::params![id, sha256, size as i64],
            )
            .map_err(db_error)?;
            Ok(())
        }
    }
}

pub fn fail_collection(conn: &Connection, id: &str, summary: &str) -> Result<(), String> {
    conn.execute(
        "UPDATE evidence_collections SET status = 'failed', summary = ?2 WHERE id = ?1",
        [id, summary],
    )
    .map_err(db_error)?;
    Ok(())
}

fn lock(db: &Mutex<Connection>) -> Result<MutexGuard<'_, Connection>, String> {
    db.lock().map_err(|e| e.to_string())
}

/// The plain archive in a temporary file, checked against its recorded hash.
/// The database is locked only to look the record up.
pub(crate) fn unsealed(
    db: &Mutex<Connection>,
    data_dir: &Path,
    id: &str,
    key: &[u8; 32],
) -> Result<tempfile::NamedTempFile, String> {
    let expected: Option<String> = lock(db)?
        .query_row(
            "SELECT sha256 FROM evidence_collections WHERE id = ?1",
            [id],
            |r| r.get(0),
        )
        .map_err(|_| "Unknown collection".to_string())?;
    let expected = expected.ok_or("This collection has no archive")?;
    let mut sealed = std::fs::File::open(archive_path(data_dir, id)?)
        .map_err(|_| "The stored archive is missing".to_string())?;
    let folder = evidence_folder(data_dir)?;
    let mut plain = tempfile::NamedTempFile::new_in(folder).map_err(|e| e.to_string())?;
    seal::open(&mut sealed, &mut plain, key)?;
    plain.flush().map_err(|e| e.to_string())?;
    if hash_file(plain.path())?.0 != expected {
        return Err("The stored archive does not match its recorded hash".into());
    }
    Ok(plain)
}

/// Write out the plain copy the user asked for.
pub fn export(
    db: &Mutex<Connection>,
    data_dir: &Path,
    id: &str,
    to: &mut dyn Write,
    key: &[u8; 32],
) -> Result<(), String> {
    let mut plain = unsealed(db, data_dir, id, key)?;
    plain.rewind().map_err(|e| e.to_string())?;
    let mut piece = vec![0u8; 256 * 1024];
    loop {
        let read = plain.read(&mut piece).map_err(|e| e.to_string())?;
        if read == 0 {
            break;
        }
        to.write_all(&piece[..read])
            .map_err(|e| format!("Could not save the copy: {e}"))?;
    }
    to.flush()
        .map_err(|e| format!("Could not save the copy: {e}"))
}

/// Call once the user really has the copy: it lets the AI read the archive.
pub fn record_download(conn: &Connection, id: &str) -> Result<(), String> {
    let tx = conn.unchecked_transaction().map_err(db_error)?;
    let updated = tx
        .execute(
            "UPDATE evidence_collections SET downloaded_at = datetime('now') WHERE id = ?1",
            [id],
        )
        .map_err(db_error)?;
    if updated == 0 {
        return Err("Unknown collection".into());
    }
    write_audit_event(&tx, "evidence_download", "evidence_collection", id, "")
        .map_err(|e| format!("Could not record the download: {e}"))?;
    tx.commit().map_err(db_error)
}

/// The archive for the model to read, only after the user has a copy.
pub fn archive_for_ai(
    db: &Mutex<Connection>,
    data_dir: &Path,
    id: &str,
    key: &[u8; 32],
) -> Result<tempfile::NamedTempFile, String> {
    let downloaded: Option<String> = lock(db)?
        .query_row(
            "SELECT downloaded_at FROM evidence_collections WHERE id = ?1",
            [id],
            |r| r.get(0),
        )
        .map_err(|_| "Unknown collection".to_string())?;
    if downloaded.is_none() {
        return Err("The user must download this archive before it can be read".into());
    }
    let plain = unsealed(db, data_dir, id, key)?;
    write_audit_event(
        &*lock(db)?,
        "evidence_ai_read",
        "evidence_collection",
        id,
        "",
    )
    .map_err(|e| format!("Could not record the read: {e}"))?;
    Ok(plain)
}

/// The files of an issue's collections. Their rows cascade with the issue;
/// the files are removed after that has been committed.
pub fn issue_archives(
    conn: &Connection,
    data_dir: &Path,
    issue_id: &str,
) -> Result<Vec<PathBuf>, String> {
    let mut statement = conn
        .prepare("SELECT id FROM evidence_collections WHERE issue_id = ?1")
        .map_err(db_error)?;
    let ids = statement
        .query_map([issue_id], |r| r.get::<_, String>(0))
        .and_then(Iterator::collect::<Result<Vec<_>, _>>)
        .map_err(db_error)?;
    ids.iter().map(|id| archive_path(data_dir, id)).collect()
}

/// Tries every file, and reports the last failure.
pub fn remove_archives(files: &[PathBuf]) -> Result<(), String> {
    let mut result = Ok(());
    for file in files {
        match std::fs::remove_file(file) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => result = Err(format!("Could not remove stored evidence: {e}")),
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    use std::sync::Mutex;

    const KEY: [u8; 32] = [3; 32];

    fn db() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        crate::db::migrations::run_migrations(&conn).unwrap();
        conn.execute("INSERT INTO issues (id, title) VALUES ('i1', 't')", [])
            .unwrap();
        conn
    }

    fn input(name: &str) -> TargetInput {
        TargetInput {
            id: None,
            name: name.into(),
            hostname: "web.example".into(),
            port: 22,
            username: "ops".into(),
            os: "linux".into(),
            key_path: None,
            secret: None,
            secret_kind: None,
            jump_target_id: None,
            use_sudo: false,
        }
    }

    #[test]
    fn a_secret_is_stored_encrypted_and_never_listed() {
        let conn = db();
        let mut target = input("web");
        target.secret = Some("hunter2".into());
        target.secret_kind = Some("password".into());
        let id = save_target(&conn, &target).unwrap();
        let stored: String = conn
            .query_row("SELECT encrypted_secret FROM evidence_targets", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert!(!stored.contains("hunter2"));
        let listed = list_targets(&conn).unwrap();
        assert!(listed[0].has_secret);
        assert!(!serde_json::to_string(&listed).unwrap().contains("hunter2"));
        assert_eq!(
            login(&conn, &id).unwrap().target.config.password.as_deref(),
            Some("hunter2")
        );
        // Saving again without a secret keeps the stored one.
        target.id = Some(id.clone());
        target.secret = None;
        save_target(&conn, &target).unwrap();
        assert!(login(&conn, &id).unwrap().target.config.password.is_some());
    }

    #[test]
    fn each_kind_of_secret_goes_to_its_own_place() {
        let conn = db();
        for (kind, name) in [("passphrase", "a"), ("key", "b")] {
            let mut target = input(name);
            target.secret = Some("s".into());
            target.secret_kind = Some(kind.into());
            let id = save_target(&conn, &target).unwrap();
            let config = login(&conn, &id).unwrap().target.config;
            assert_eq!(config.password, None);
            assert_eq!(config.key_passphrase.is_some(), kind == "passphrase");
            assert_eq!(config.private_key_data.is_some(), kind == "key");
        }
    }

    #[test]
    fn bad_targets_are_refused() {
        let conn = db();
        for change in [
            (|t: &mut TargetInput| t.name = " ".into()) as fn(&mut TargetInput),
            |t| t.hostname = "-oProxyCommand=x".into(),
            |t| t.hostname = "a b".into(),
            |t| t.port = 0,
            |t| t.username = String::new(),
            |t| t.os = "plan9".into(),
            |t| t.secret_kind = Some("token".into()),
            |t| t.jump_target_id = Some("missing".into()),
        ] {
            let mut target = input("web");
            change(&mut target);
            assert!(save_target(&conn, &target).is_err(), "{target:?}");
        }
    }

    #[test]
    fn one_jump_host_and_it_cannot_be_removed_while_used() {
        let conn = db();
        let jump = save_target(&conn, &input("jump")).unwrap();
        let mut inner = input("db");
        inner.jump_target_id = Some(jump.clone());
        let inner_id = save_target(&conn, &inner).unwrap();
        assert!(login(&conn, &inner_id).unwrap().jump.is_some());
        let mut third = input("third");
        third.jump_target_id = Some(inner_id.clone());
        assert!(save_target(&conn, &third).is_err());
        let error = delete_target(&conn, &jump).unwrap_err();
        assert!(error.contains("jump host"), "{error}");
    }

    #[test]
    fn a_confirmed_host_key_is_forgotten_when_the_address_changes() {
        let conn = db();
        let mut target = input("web");
        let id = save_target(&conn, &target).unwrap();
        confirm_host_key(&conn, &id, "SHA256:abc").unwrap();
        target.id = Some(id.clone());
        target.username = "other".into();
        save_target(&conn, &target).unwrap();
        assert_eq!(
            login(&conn, &id).unwrap().target.host_key.as_deref(),
            Some("SHA256:abc")
        );
        target.port = 2222;
        save_target(&conn, &target).unwrap();
        assert_eq!(login(&conn, &id).unwrap().target.host_key, None);
        assert!(confirm_host_key(&conn, &id, "not a fingerprint").is_err());
    }

    fn finished(conn: &Connection, dir: &std::path::Path) -> String {
        let id = start_collection(conn, "i1", "t1", "web.example", &["system"], "why").unwrap();
        let mut archive = tempfile::NamedTempFile::new().unwrap();
        std::io::Write::write_all(&mut archive, b"zip bytes").unwrap();
        let sealed = seal_archive(dir, &id, archive.path(), &KEY).unwrap();
        finish_collection(conn, dir, &id, &sealed, "complete", "{}").unwrap();
        id
    }

    #[test]
    fn the_archive_is_encrypted_and_the_ai_waits_for_a_download() {
        let db = Mutex::new(db());
        let dir = tempfile::tempdir().unwrap();
        let id = finished(&db.lock().unwrap(), dir.path());
        let stored = std::fs::read(archive_path(dir.path(), &id).unwrap()).unwrap();
        assert!(!stored.windows(9).any(|w| w == b"zip bytes"));
        let error = archive_for_ai(&db, dir.path(), &id, &KEY).unwrap_err();
        assert!(error.contains("download"), "{error}");

        let mut copy = Vec::new();
        export(&db, dir.path(), &id, &mut copy, &KEY).unwrap();
        record_download(&db.lock().unwrap(), &id).unwrap();
        assert_eq!(copy, b"zip bytes");
        let read = archive_for_ai(&db, dir.path(), &id, &KEY).unwrap();
        assert_eq!(std::fs::read(read.path()).unwrap(), b"zip bytes");

        let conn = db.lock().unwrap();
        let audited: Vec<String> = conn
            .prepare("SELECT action FROM audit_log ORDER BY rowid")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(audited, ["evidence_download", "evidence_ai_read"]);
    }

    #[test]
    fn a_stored_archive_that_was_replaced_is_not_handed_out() {
        let db = Mutex::new(db());
        let dir = tempfile::tempdir().unwrap();
        let id = finished(&db.lock().unwrap(), dir.path());
        let mut other = Vec::new();
        crate::collect::seal::seal(&mut &b"other"[..], &mut other, &KEY).unwrap();
        std::fs::write(archive_path(dir.path(), &id).unwrap(), other).unwrap();
        assert!(export(&db, dir.path(), &id, &mut Vec::new(), &KEY).is_err());
        let conn = db.lock().unwrap();
        let downloaded: Option<String> = conn
            .query_row("SELECT downloaded_at FROM evidence_collections", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(downloaded, None);
    }

    #[test]
    fn archives_leave_the_disk_with_their_issue_and_ids_are_never_paths() {
        let conn = db();
        let dir = tempfile::tempdir().unwrap();
        let id = finished(&conn, dir.path());
        let path = archive_path(dir.path(), &id).unwrap();
        assert!(path.exists());
        let files = issue_archives(&conn, dir.path(), "i1").unwrap();
        remove_archives(&files).unwrap();
        assert!(!path.exists());
        for bad in ["../../etc/passwd", "", "a/b"] {
            assert!(archive_path(dir.path(), bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn changing_the_kind_of_secret_drops_the_old_one() {
        let conn = db();
        let mut target = input("web");
        target.secret = Some("key material".into());
        target.secret_kind = Some("key".into());
        let id = save_target(&conn, &target).unwrap();
        target.id = Some(id.clone());
        target.secret = None;
        target.secret_kind = Some("password".into());
        save_target(&conn, &target).unwrap();
        assert_eq!(login(&conn, &id).unwrap().target.config.password, None);
        assert!(!list_targets(&conn).unwrap()[0].has_secret);
        target.secret = Some("s".into());
        target.secret_kind = None;
        assert!(save_target(&conn, &target).is_err());
    }

    #[test]
    fn a_jump_host_cannot_be_given_a_jump_of_its_own() {
        let conn = db();
        let a = save_target(&conn, &input("a")).unwrap();
        let b = save_target(&conn, &input("b")).unwrap();
        let mut c = input("c");
        c.jump_target_id = Some(a.clone());
        save_target(&conn, &c).unwrap();
        let mut edited = input("a");
        edited.id = Some(a);
        edited.jump_target_id = Some(b);
        assert!(save_target(&conn, &edited).is_err());
    }

    #[test]
    fn an_archive_whose_record_is_gone_is_not_kept() {
        let conn = db();
        let dir = tempfile::tempdir().unwrap();
        let id = start_collection(&conn, "i1", "t1", "h", &["system"], "why").unwrap();
        let mut archive = tempfile::NamedTempFile::new().unwrap();
        std::io::Write::write_all(&mut archive, b"zip").unwrap();
        let sealed = seal_archive(dir.path(), &id, archive.path(), &KEY).unwrap();
        conn.execute("DELETE FROM evidence_collections", [])
            .unwrap();
        assert!(finish_collection(&conn, dir.path(), &id, &sealed, "complete", "{}").is_err());
        assert!(!archive_path(dir.path(), &id).unwrap().exists());
    }

    #[test]
    fn recovery_closes_interrupted_records_and_removes_plain_copies() {
        let conn = db();
        let dir = tempfile::tempdir().unwrap();
        let kept = finished(&conn, dir.path());
        let cut = start_collection(&conn, "i1", "t1", "h", &["system"], "why").unwrap();
        let plain = dir.path().join("evidence").join(".tmpLEFT");
        std::fs::write(&plain, b"plain").unwrap();
        drop(recover(&conn, dir.path(), &KEY).unwrap());
        assert!(!plain.exists());
        assert!(archive_path(dir.path(), &kept).unwrap().exists());
        assert_eq!(collection(&conn, &cut).unwrap().status, "failed");
        assert_eq!(collection(&conn, &kept).unwrap().status, "complete");
    }

    #[test]
    fn a_second_instance_leaves_the_first_ones_work_alone() {
        let conn = db();
        let dir = tempfile::tempdir().unwrap();
        let first = recover(&conn, dir.path(), &KEY).unwrap();
        let running = start_collection(&conn, "i1", "t1", "h", &["system"], "why").unwrap();
        let plain = dir.path().join("evidence").join(".tmpBUSY");
        std::fs::write(&plain, b"plain").unwrap();
        let second = recover(&conn, dir.path(), &KEY).unwrap();
        assert!(plain.exists());
        assert_eq!(collection(&conn, &running).unwrap().status, "running");
        drop((first, second));
        drop(recover(&conn, dir.path(), &KEY).unwrap());
        assert!(!plain.exists());
    }

    #[test]
    fn recovery_adopts_a_sealed_archive_and_removes_an_unowned_one() {
        let conn = db();
        let dir = tempfile::tempdir().unwrap();
        // Cut off between storing the file and updating the record.
        let id = start_collection(&conn, "i1", "t1", "h", &["system"], "why").unwrap();
        let mut archive = tempfile::NamedTempFile::new().unwrap();
        std::io::Write::write_all(&mut archive, b"zip").unwrap();
        seal_archive(dir.path(), &id, archive.path(), &KEY).unwrap();
        let unowned = uuid::Uuid::now_v7().to_string();
        seal_archive(dir.path(), &unowned, archive.path(), &KEY).unwrap();
        // Something that cannot be removed does not stop the rest.
        std::fs::create_dir(dir.path().join("evidence").join("aaa")).unwrap();
        drop(recover(&conn, dir.path(), &KEY).unwrap());
        assert!(!archive_path(dir.path(), &unowned).unwrap().exists());
        let record = collection(&conn, &id).unwrap();
        assert_eq!((record.status.as_str(), record.size), ("partial", Some(3)));
        let db = Mutex::new(conn);
        let mut copy = Vec::new();
        export(&db, dir.path(), &id, &mut copy, &KEY).unwrap();
        record_download(&db.lock().unwrap(), &id).unwrap();
        assert_eq!(copy, b"zip");
    }

    #[test]
    fn a_database_error_keeps_the_archive() {
        let conn = db();
        let dir = tempfile::tempdir().unwrap();
        let id = start_collection(&conn, "i1", "t1", "h", &["system"], "why").unwrap();
        let archive = tempfile::NamedTempFile::new().unwrap();
        let sealed = seal_archive(dir.path(), &id, archive.path(), &KEY).unwrap();
        conn.execute_batch(
            "CREATE TRIGGER busy BEFORE UPDATE ON evidence_collections
             BEGIN SELECT RAISE(ABORT, 'disk full'); END;",
        )
        .unwrap();
        assert!(finish_collection(&conn, dir.path(), &id, &sealed, "complete", "{}").is_err());
        assert!(archive_path(dir.path(), &id).unwrap().exists());
    }

    #[test]
    fn every_archive_is_tried_even_when_one_cannot_be_removed() {
        let dir = tempfile::tempdir().unwrap();
        let stuck = dir.path().join("stuck");
        std::fs::create_dir(&stuck).unwrap();
        let file = dir.path().join("file");
        std::fs::write(&file, b"x").unwrap();
        assert!(remove_archives(&[stuck, file.clone()]).is_err());
        assert!(!file.exists());
    }

    #[test]
    fn the_lock_taken_at_start_up_outlives_the_call() {
        let conn = db();
        let dir = tempfile::tempdir().unwrap();
        start_up(&conn, dir.path());
        let other = std::fs::File::open(dir.path().join("evidence").join(LOCK_FILE)).unwrap();
        assert!(other.try_lock().is_err());
    }

    #[test]
    fn a_failed_tidy_still_leaves_this_instance_locked() {
        let conn = db();
        let dir = tempfile::tempdir().unwrap();
        conn.execute_batch("DROP TABLE evidence_collections")
            .unwrap();
        let _lock = recover(&conn, dir.path(), &KEY).unwrap();
        let other = std::fs::File::open(dir.path().join("evidence").join(LOCK_FILE)).unwrap();
        assert!(other.try_lock().is_err());
    }

    #[test]
    fn a_stored_secret_does_not_follow_a_target_to_a_new_address() {
        let conn = db();
        let jump = save_target(&conn, &input("jump")).unwrap();
        for change in [
            (|t: &mut TargetInput, _: &str| t.hostname = "other.example".into())
                as fn(&mut TargetInput, &str),
            |t, _| t.port = 2222,
            |t, jump| t.jump_target_id = Some(jump.to_string()),
        ] {
            let mut target = input("web");
            target.secret = Some("hunter2".into());
            target.secret_kind = Some("password".into());
            let id = save_target(&conn, &target).unwrap();
            target.id = Some(id.clone());
            target.secret = None;
            change(&mut target, &jump);
            save_target(&conn, &target).unwrap();
            assert_eq!(login(&conn, &id).unwrap().target.config.password, None);
            delete_target(&conn, &id).unwrap();
        }
    }

    #[test]
    fn a_missing_target_or_collection_is_not_recorded_as_done() {
        let conn = db();
        assert!(confirm_host_key(&conn, "gone", "SHA256:abc").is_err());
        assert!(record_download(&conn, "gone").is_err());
        let audited: i64 = conn
            .query_row("SELECT count(*) FROM audit_log", [], |r| r.get(0))
            .unwrap();
        assert_eq!(audited, 0);
    }

    #[test]
    fn moving_a_jump_host_drops_the_secrets_and_pins_behind_it() {
        let conn = db();
        let mut jump = input("jump");
        let jump_id = save_target(&conn, &jump).unwrap();
        let mut inner = input("db");
        inner.jump_target_id = Some(jump_id.clone());
        inner.secret = Some("hunter2".into());
        inner.secret_kind = Some("password".into());
        let inner_id = save_target(&conn, &inner).unwrap();
        confirm_host_key(&conn, &inner_id, "SHA256:abc").unwrap();
        jump.id = Some(jump_id);
        save_target(&conn, &jump).unwrap();
        assert!(login(&conn, &inner_id)
            .unwrap()
            .target
            .config
            .password
            .is_some());
        jump.hostname = "elsewhere.example".into();
        save_target(&conn, &jump).unwrap();
        let behind = login(&conn, &inner_id).unwrap().target;
        assert_eq!(behind.config.password, None);
        assert_eq!(behind.host_key, None);
    }

    #[test]
    fn a_saved_host_key_can_be_forgotten_and_that_is_audited() {
        let conn = db();
        let id = save_target(&conn, &input("web")).unwrap();
        confirm_host_key(&conn, &id, "SHA256:abc").unwrap();
        forget_host_key(&conn, &id).unwrap();
        assert_eq!(login(&conn, &id).unwrap().target.host_key, None);
        assert!(forget_host_key(&conn, "gone").is_err());
        let last: String = conn
            .query_row(
                "SELECT action FROM audit_log ORDER BY rowid DESC LIMIT 1",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(last, "evidence_host_key_forgotten");
    }
}
