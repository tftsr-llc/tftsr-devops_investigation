//! Automatic import of kubeconfig files from `~/.kube/` and one optional
//! user-chosen directory, plus the persisted settings that go with it.
//!
//! Entries created here carry a `source_path`; manually uploaded entries have
//! none and are never modified or removed by this module.

use crate::state::AppState;
use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tauri::{Emitter, Manager};

/// Files larger than this are never read; real kubeconfigs are a few KiB.
pub const MAX_KUBECONFIG_BYTES: u64 = 1024 * 1024;
const POLL_INTERVAL: Duration = Duration::from_secs(10);

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct SyncSummary {
    pub added: usize,
    pub updated: usize,
    pub removed: usize,
}

#[derive(Debug, Default)]
pub struct SyncOutcome {
    pub summary: SyncSummary,
    /// Ids whose content changed or which were removed; any in-memory cluster
    /// client built from them is stale.
    pub changed_ids: Vec<String>,
    /// The subset whose client must be discarded, not rebuilt: the user has to
    /// choose it again.
    pub dropped_ids: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SyncSettings {
    pub watch_dir: Option<String>,
    pub verify_certificates: bool,
}

pub fn load_settings(conn: &Connection) -> Result<SyncSettings, String> {
    conn.query_row(
        "SELECT watch_dir, verify_certificates FROM kubeconfig_sync_settings WHERE id = 1",
        [],
        |row| {
            Ok(SyncSettings {
                watch_dir: row.get(0)?,
                verify_certificates: row.get::<_, i64>(1)? != 0,
            })
        },
    )
    .map_err(|e| format!("Failed to load kubeconfig settings: {e}"))
}

pub fn store_watch_dir(conn: &Connection, dir: Option<&str>) -> Result<(), String> {
    conn.execute(
        "UPDATE kubeconfig_sync_settings SET watch_dir = ?1 WHERE id = 1",
        params![dir],
    )
    .map_err(|e| format!("Failed to save watch directory: {e}"))?;
    Ok(())
}

pub fn store_verify_certificates(conn: &Connection, enabled: bool) -> Result<(), String> {
    conn.execute(
        "UPDATE kubeconfig_sync_settings SET verify_certificates = ?1 WHERE id = 1",
        params![enabled as i64],
    )
    .map_err(|e| format!("Failed to save certificate setting: {e}"))?;
    Ok(())
}

/// Store and audit together, or not at all.
pub fn change_verify_certificates(conn: &Connection, enabled: bool) -> Result<(), String> {
    let tx = conn.unchecked_transaction().map_err(db_err)?;
    store_verify_certificates(&tx, enabled)?;
    audit_setting(
        &tx,
        "kubeconfig_verify_certificates_changed",
        serde_json::json!({ "enabled": enabled }),
    )?;
    tx.commit().map_err(db_err)
}

/// Store and audit together, or not at all.
pub fn change_watch_dir(conn: &Connection, dir: Option<&str>) -> Result<(), String> {
    let tx = conn.unchecked_transaction().map_err(db_err)?;
    store_watch_dir(&tx, dir)?;
    audit_setting(
        &tx,
        "kubeconfig_watch_dir_changed",
        serde_json::json!({ "watch_dir": dir }),
    )?;
    tx.commit().map_err(db_err)
}

fn audit_setting(
    conn: &Connection,
    action: &str,
    details: serde_json::Value,
) -> Result<(), String> {
    crate::audit::log::write_audit_event(
        conn,
        action,
        "settings",
        "kubeconfig",
        &details.to_string(),
    )
    .map_err(|e| format!("Failed to audit setting change: {e}"))
}

/// Validate a user-chosen watch directory. Empty means "none".
pub fn validate_watch_dir(dir: Option<&str>) -> Result<Option<String>, String> {
    let Some(dir) = dir.filter(|d| !d.trim().is_empty()) else {
        return Ok(None);
    };
    let path = Path::new(dir);
    if !path.is_absolute() || !path.is_dir() {
        return Err(format!("Not an existing directory: {dir}"));
    }
    Ok(Some(dir.to_string()))
}

struct Parsed {
    context: String,
    cluster_url: String,
}

/// `Some` only for a kubeconfig with at least one context; uses
/// `current-context` when it names one, otherwise the first.
fn parse(content: &str) -> Option<Parsed> {
    let doc: serde_yaml::Value = serde_yaml::from_str(content).ok()?;
    let clusters = doc.get("clusters")?.as_sequence()?;
    let contexts = doc.get("contexts")?.as_sequence()?;
    let name_of = |v: &serde_yaml::Value| v.get("name").and_then(|n| n.as_str()).map(String::from);
    let current = doc.get("current-context").and_then(|c| c.as_str());
    let context = contexts
        .iter()
        .find(|c| name_of(c).as_deref() == current && current.is_some())
        .or_else(|| contexts.first())?;
    let cluster_name = context.get("context")?.get("cluster")?.as_str()?;
    let cluster_url = clusters
        .iter()
        .find(|c| name_of(c).as_deref() == Some(cluster_name))
        .and_then(|c| c.get("cluster")?.get("server")?.as_str())
        .unwrap_or_default()
        .to_string();
    Some(Parsed {
        context: name_of(context)?,
        cluster_url,
    })
}

struct Found {
    path: PathBuf,
    name: String,
    content: String,
    hash: String,
    parsed: Parsed,
}

/// Read one candidate. Anything that is not a small regular file (symlinks are
/// followed) holding a kubeconfig is silently ignored.
fn read_candidate(path: PathBuf) -> Option<Found> {
    let meta = std::fs::metadata(&path).ok()?;
    if !meta.is_file() || meta.len() > MAX_KUBECONFIG_BYTES {
        return None;
    }
    let mut content = String::new();
    std::fs::File::open(&path)
        .ok()?
        .take(MAX_KUBECONFIG_BYTES)
        .read_to_string(&mut content)
        .ok()?;
    let parsed = parse(&content)?;
    Some(Found {
        name: path.file_name()?.to_string_lossy().into_owned(),
        hash: format!("{:x}", Sha256::digest(content.as_bytes())),
        path,
        content,
        parsed,
    })
}

/// The directories to scan, without listing the same one twice.
fn source_dirs<'a>(kube_dir: &'a Path, watch_dir: Option<&'a Path>) -> Vec<&'a Path> {
    let mut dirs = vec![kube_dir];
    if let Some(watch) = watch_dir {
        let same = watch == kube_dir
            || matches!(
                (watch.canonicalize(), kube_dir.canonicalize()),
                (Ok(a), Ok(b)) if a == b
            );
        if !same {
            dirs.push(watch);
        }
    }
    dirs
}

fn scan(dirs: &[&Path]) -> Vec<Found> {
    let mut found = Vec::new();
    for dir in dirs {
        // An unreadable directory contributes nothing and removes nothing.
        let Ok(entries) = std::fs::read_dir(dir) else {
            continue;
        };
        let mut paths: Vec<PathBuf> = entries
            .filter_map(Result::ok)
            .map(|e| dir.join(e.file_name()))
            .collect();
        paths.sort();
        found.extend(paths.into_iter().filter_map(read_candidate));
    }
    found
}

struct Entry {
    id: String,
    source_path: String,
    source_hash: String,
    context: String,
    is_active: bool,
    encrypted_content: String,
}

fn db_err(e: rusqlite::Error) -> String {
    format!("Kubeconfig sync database error: {e}")
}

fn auto_entries(conn: &Connection) -> Result<Vec<Entry>, String> {
    let mut stmt = conn
        .prepare(
            "SELECT id, source_path, source_hash, context, is_active, encrypted_content
             FROM kubeconfig_files
             WHERE source_path IS NOT NULL",
        )
        .map_err(db_err)?;
    let entries = stmt
        .query_map([], |row| {
            Ok(Entry {
                id: row.get(0)?,
                source_path: row.get(1)?,
                source_hash: row.get::<_, Option<String>>(2)?.unwrap_or_default(),
                context: row.get(3)?,
                is_active: row.get::<_, i64>(4)? != 0,
                encrypted_content: row.get(5)?,
            })
        })
        .map_err(db_err)?
        .collect::<Result<_, _>>()
        .map_err(db_err)?;
    Ok(entries)
}

/// Content and (context, cluster URL) of every manually uploaded entry.
fn manual_entries(conn: &Connection) -> Result<Vec<(Option<String>, Parsed)>, String> {
    let mut stmt = conn
        .prepare(
            "SELECT encrypted_content, context, cluster_url FROM kubeconfig_files
             WHERE source_path IS NULL",
        )
        .map_err(db_err)?;
    let entries = stmt
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, Option<String>>(2)?,
            ))
        })
        .map_err(db_err)?
        .map(|row| {
            let (encrypted, context, cluster_url) = row.map_err(db_err)?;
            let content = crate::integrations::auth::decrypt_token(&encrypted).ok();
            // Re-parse so both sides of the comparison come from one parser.
            let parsed = content.as_deref().and_then(parse).unwrap_or(Parsed {
                context,
                cluster_url: cluster_url.unwrap_or_default(),
            });
            Ok((content, parsed))
        })
        .collect();
    entries
}

fn unique_name(conn: &Connection, name: &str) -> Result<String, String> {
    let mut candidate = name.to_string();
    let mut n = 1;
    while conn
        .query_row(
            "SELECT COUNT(*) FROM kubeconfig_files WHERE name = ?1",
            params![candidate],
            |row| row.get::<_, i64>(0),
        )
        .map_err(db_err)?
        > 0
    {
        n += 1;
        candidate = format!("{name} ({n})");
    }
    Ok(candidate)
}

/// The file is missing from a directory that can itself be listed. A missing or
/// unreadable directory (unmounted volume, lost share) proves nothing.
fn confirmed_gone(path: &Path) -> bool {
    matches!(std::fs::metadata(path), Err(e) if e.kind() == std::io::ErrorKind::NotFound)
        && path.parent().is_some_and(|p| std::fs::read_dir(p).is_ok())
}

fn reconcile(conn: &Connection, dirs: &[&Path], found: Vec<Found>) -> Result<SyncOutcome, String> {
    let mut outcome = SyncOutcome::default();
    let tx = conn.unchecked_transaction().map_err(db_err)?;

    let mut existing = HashMap::new();
    for entry in auto_entries(&tx)? {
        let path = Path::new(&entry.source_path);
        let in_scope = path.parent().is_some_and(|p| dirs.contains(&p));
        if !in_scope || confirmed_gone(path) {
            tx.execute(
                "DELETE FROM kubeconfig_files WHERE id = ?1",
                params![entry.id],
            )
            .map_err(db_err)?;
            if entry.is_active {
                set_active_lost(&tx, true)?;
            }
            outcome.summary.removed += 1;
            outcome.dropped_ids.push(entry.id.clone());
            outcome.changed_ids.push(entry.id);
        } else {
            existing.insert(entry.source_path.clone(), entry);
        }
    }

    // A dismissal lasts only as long as the file it refers to.
    let dismissed: HashMap<String, String> = {
        let mut stmt = tx
            .prepare("SELECT source_path, source_hash FROM kubeconfig_sync_dismissed")
            .map_err(db_err)?;
        let rows = stmt
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .map_err(db_err)?
            .collect::<Result<_, _>>()
            .map_err(db_err)?;
        rows
    };
    for path in dismissed.keys() {
        if confirmed_gone(Path::new(path)) {
            forget_dismissal(&tx, path)?;
        }
    }

    let manual = manual_entries(&tx)?;
    for mut file in found {
        let source_path = file.path.to_string_lossy().into_owned();
        let current = existing.get(&source_path);
        match current {
            Some(entry) if entry.source_hash == file.hash => continue,
            None if dismissed.get(&source_path) == Some(&file.hash) => continue,
            None if manual.iter().any(|(content, parsed)| {
                content.as_deref() == Some(file.content.as_str())
                    || (parsed.context == file.parsed.context
                        && parsed.cluster_url == file.parsed.cluster_url)
            }) =>
            {
                continue
            }
            _ => {}
        }

        // Compared above as written on disk; stored with usable paths.
        let dir = file.path.parent().unwrap_or(Path::new("/"));
        file.content = absolutize_paths(&file.content, dir);
        let mut deactivate = false;
        if let Some(entry) = current {
            match pin_context(&file.content, &entry.context) {
                Some(pinned) => {
                    file.parsed = parse(&pinned).unwrap_or(file.parsed);
                    file.content = pinned;
                }
                // The context the user was on is gone; do not pick another for them.
                None => deactivate = entry.is_active,
            }
            // The user chose this entry for where it pointed and how it logged
            // in; if either moved, they have to choose it again.
            if entry.is_active && !deactivate {
                let before = crate::integrations::auth::decrypt_token(&entry.encrypted_content)
                    .ok()
                    .and_then(|c| connection_identity(&c));
                deactivate = before.is_none() || before != connection_identity(&file.content);
            }
        }

        let encrypted = crate::integrations::auth::encrypt_token(&file.content)?;
        if let Some(entry) = current {
            if deactivate {
                tx.execute(
                    "UPDATE kubeconfig_files SET is_active = 0 WHERE id = ?1",
                    params![entry.id],
                )
                .map_err(db_err)?;
                set_active_lost(&tx, true)?;
                outcome.dropped_ids.push(entry.id.clone());
            }
            tx.execute(
                "UPDATE kubeconfig_files
                 SET encrypted_content = ?1, context = ?2, cluster_url = ?3, source_hash = ?4
                 WHERE id = ?5",
                params![
                    encrypted,
                    file.parsed.context,
                    file.parsed.cluster_url,
                    file.hash,
                    entry.id
                ],
            )
            .map_err(db_err)?;
            outcome.summary.updated += 1;
            outcome.changed_ids.push(entry.id.clone());
        } else {
            tx.execute(
                "INSERT INTO kubeconfig_files
                 (id, name, encrypted_content, context, cluster_url, is_active, source_path, source_hash)
                 VALUES (?1, ?2, ?3, ?4, ?5, 0, ?6, ?7)",
                params![
                    uuid::Uuid::now_v7().to_string(),
                    unique_name(&tx, &file.name)?,
                    encrypted,
                    file.parsed.context,
                    file.parsed.cluster_url,
                    source_path,
                    file.hash
                ],
            )
            .map_err(db_err)?;
            forget_dismissal(&tx, &source_path)?;
            outcome.summary.added += 1;
        }
    }

    tx.commit().map_err(db_err)?;
    Ok(outcome)
}

fn forget_dismissal(conn: &Connection, source_path: &str) -> Result<(), String> {
    conn.execute(
        "DELETE FROM kubeconfig_sync_dismissed WHERE source_path = ?1",
        params![source_path],
    )
    .map_err(db_err)?;
    Ok(())
}

/// Bring the stored auto-imported entries in line with what is on disk.
pub fn sync(
    conn: &Connection,
    kube_dir: &Path,
    watch_dir: Option<&Path>,
) -> Result<SyncOutcome, String> {
    let dirs = source_dirs(kube_dir, watch_dir);
    let found = scan(&dirs);
    reconcile(conn, &dirs, found)
}

/// Make `id` the active kubeconfig.
pub fn activate(conn: &Connection, id: &str) -> Result<(), String> {
    conn.execute("UPDATE kubeconfig_files SET is_active = 0", [])
        .map_err(|e| format!("Failed to deactivate configs: {e}"))?;
    conn.execute(
        "UPDATE kubeconfig_files SET is_active = 1 WHERE id = ?1",
        params![id],
    )
    .map_err(|e| format!("Failed to activate config: {e}"))?;
    set_active_lost(conn, false)
}

fn set_active_lost(conn: &Connection, lost: bool) -> Result<(), String> {
    conn.execute(
        "UPDATE kubeconfig_sync_settings SET active_lost = ?1 WHERE id = 1",
        params![lost as i64],
    )
    .map_err(db_err)?;
    Ok(())
}

/// The entry to use when a command names none, for terminals and exec sessions: the entry
/// marked active. An error, rather than `None`, when a sync took the active entry away:
/// kubectl must not silently move to its own default cluster.
pub fn default_kubeconfig_id(conn: &Connection) -> Result<Option<String>, String> {
    default_kubeconfig_id_for(conn, None)
}

/// The default for the AI assistant: the user's local `~/.kube/config` (its auto-imported
/// copy) first, then the active entry. The local entry is passed explicitly, so kubectl never
/// falls through to some other cluster even if the active entry was lost.
pub fn ai_default_kubeconfig_id(conn: &Connection) -> Result<Option<String>, String> {
    let local = dirs::home_dir().map(|h| h.join(".kube").join("config"));
    default_kubeconfig_id_for(conn, local.as_deref())
}

/// [`default_kubeconfig_id`] with the local kubeconfig path given, so tests need
/// no real home directory.
pub fn default_kubeconfig_id_for(
    conn: &Connection,
    local_kube_config: Option<&Path>,
) -> Result<Option<String>, String> {
    if let Some(path) = local_kube_config {
        let local: Option<String> = conn
            .query_row(
                "SELECT id FROM kubeconfig_files WHERE source_path = ?1 LIMIT 1",
                params![path.to_string_lossy()],
                |row| row.get(0),
            )
            .optional()
            .map_err(db_err)?;
        if local.is_some() {
            return Ok(local);
        }
    }
    let active: Option<String> = conn
        .query_row(
            "SELECT id FROM kubeconfig_files WHERE is_active = 1 LIMIT 1",
            [],
            |row| row.get(0),
        )
        .optional()
        .map_err(db_err)?;
    if active.is_some() {
        return Ok(active);
    }
    let lost: i64 = conn
        .query_row(
            "SELECT active_lost FROM kubeconfig_sync_settings WHERE id = 1",
            [],
            |row| row.get(0),
        )
        .map_err(db_err)?;
    if lost != 0 {
        return Err(
            "The active kubeconfig was removed or its context disappeared. \
             Activate a kubeconfig in Settings before running cluster commands."
                .to_string(),
        );
    }
    Ok(None)
}

/// An entry that merely turned up in a watched directory has not been chosen by
/// the user until it is the active one. Ids that are not saved kubeconfigs are
/// left to the caller.
fn is_chosen(conn: &Connection, id: &str) -> Result<bool, String> {
    let chosen: Option<bool> = conn
        .query_row(
            "SELECT source_path IS NULL OR is_active = 1 FROM kubeconfig_files WHERE id = ?1",
            params![id],
            |row| row.get(0),
        )
        .optional()
        .map_err(db_err)?;
    Ok(chosen.unwrap_or(true))
}

/// Gate for opening a connection or terminal with a specific entry.
pub fn require_chosen(conn: &Connection, id: &str) -> Result<(), String> {
    if is_chosen(conn, id)? {
        Ok(())
    } else {
        Err(
            "This kubeconfig was imported automatically. Activate it in Settings \
             before connecting."
                .to_string(),
        )
    }
}

/// Whether the AI may run kubectl against this entry. Every saved entry the user has chosen
/// (uploaded, or activated) is allowed, as is the user's own `~/.kube/config`. An entry that
/// merely turned up in a watched directory is allowed only if it is inert: kubectl runs
/// whatever a kubeconfig names in `exec`/`auth-provider` and sends the contents of
/// `tokenFile` to its server, and the command classifier cannot see that, so a read-only
/// `kubectl get` against such a file would run code with no approval.
pub fn ai_may_use(conn: &Connection, id: &str) -> Result<(), String> {
    let local = dirs::home_dir().map(|h| h.join(".kube").join("config"));
    ai_may_use_for(conn, id, local.as_deref())
}

pub fn ai_may_use_for(
    conn: &Connection,
    id: &str,
    local_kube_config: Option<&Path>,
) -> Result<(), String> {
    if is_chosen(conn, id)? {
        return Ok(());
    }
    let row: Option<(String, Option<String>)> = conn
        .query_row(
            "SELECT encrypted_content, source_path FROM kubeconfig_files WHERE id = ?1",
            params![id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()
        .map_err(db_err)?;
    let Some((encrypted, source)) = row else {
        return Ok(());
    };
    if let (Some(src), Some(local)) = (source.as_deref(), local_kube_config) {
        if Path::new(src) == local {
            return Ok(());
        }
    }
    let refuse = || {
        Err(
            "This kubeconfig was imported automatically and can run a program or read a token \
             file when used. Activate it in Settings first to trust it."
                .to_string(),
        )
    };
    let Ok(content) = crate::integrations::auth::decrypt_token(&encrypted) else {
        return refuse();
    };
    match serde_yaml::from_str::<serde_yaml::Value>(&content) {
        Ok(doc) if !runs_code_or_reads_tokens(&doc) => Ok(()),
        _ => refuse(),
    }
}

/// True if any mapping in the document has an `exec`, `auth-provider`, `tokenFile` or
/// `token-file` key (anywhere, so merge keys and odd nesting cannot hide one).
fn runs_code_or_reads_tokens(v: &serde_yaml::Value) -> bool {
    match v {
        serde_yaml::Value::Mapping(m) => m.iter().any(|(k, val)| {
            matches!(
                k.as_str(),
                Some("exec" | "auth-provider" | "tokenFile" | "token-file")
            ) || runs_code_or_reads_tokens(val)
        }),
        serde_yaml::Value::Sequence(s) => s.iter().any(runs_code_or_reads_tokens),
        _ => false,
    }
}

/// What decides where the current context connects and what runs to log in.
/// `None` if that cannot be established.
fn connection_identity(content: &str) -> Option<Vec<serde_yaml::Value>> {
    let doc: serde_yaml::Value = serde_yaml::from_str(content).ok()?;
    // A merge key can supply any of these fields indirectly.
    if has_merge_key(&doc) {
        return None;
    }
    let named = |list: &str, name: &serde_yaml::Value| {
        doc.get(list)?
            .as_sequence()?
            .iter()
            .find(|e| e.get("name") == Some(name))
    };
    let current = doc.get("current-context")?;
    let context = named("contexts", current)
        .or_else(|| doc.get("contexts")?.as_sequence()?.first())?
        .get("context")?;
    let cluster = named("clusters", context.get("cluster")?)?.get("cluster")?;
    let user = context
        .get("user")
        .and_then(|u| named("users", u))
        .and_then(|u| u.get("user"));
    let field = |owner: Option<&serde_yaml::Value>, key: &str| {
        owner
            .and_then(|o| o.get(key))
            .cloned()
            .unwrap_or(serde_yaml::Value::Null)
    };
    Some(vec![
        field(Some(cluster), "server"),
        field(Some(cluster), "proxy-url"),
        field(Some(cluster), "certificate-authority"),
        field(Some(cluster), "certificate-authority-data"),
        field(Some(cluster), "insecure-skip-tls-verify"),
        field(Some(cluster), "tls-server-name"),
        field(user, "exec"),
        field(user, "auth-provider"),
        field(user, "tokenFile"),
    ])
}

fn has_merge_key(value: &serde_yaml::Value) -> bool {
    match value {
        serde_yaml::Value::Mapping(map) => map
            .iter()
            .any(|(k, v)| k.as_str() == Some("<<") || has_merge_key(v)),
        serde_yaml::Value::Sequence(items) => items.iter().any(has_merge_key),
        serde_yaml::Value::Tagged(tagged) => has_merge_key(&tagged.value),
        _ => false,
    }
}

/// kubectl resolves relative paths against the kubeconfig's own directory, but
/// it is handed a temporary copy elsewhere, so make them absolute on import.
fn absolutize_paths(content: &str, dir: &Path) -> String {
    fn fix(
        owner: Option<&mut serde_yaml::Value>,
        key: &str,
        dir: &Path,
        bare_is_path: bool,
    ) -> bool {
        let Some(value) = owner.and_then(|o| o.get_mut(key)) else {
            return false;
        };
        let Some(text) = value.as_str() else {
            return false;
        };
        let is_path = bare_is_path || text.contains(['/', '\\']);
        if text.is_empty() || !is_path || Path::new(text).is_absolute() {
            return false;
        }
        *value = dir.join(text).to_string_lossy().into_owned().into();
        true
    }

    let Ok(mut doc) = serde_yaml::from_str::<serde_yaml::Value>(content) else {
        return content.to_string();
    };
    let mut changed = false;
    if let Some(clusters) = doc.get_mut("clusters").and_then(|c| c.as_sequence_mut()) {
        for entry in clusters {
            changed |= fix(entry.get_mut("cluster"), "certificate-authority", dir, true);
        }
    }
    if let Some(users) = doc.get_mut("users").and_then(|u| u.as_sequence_mut()) {
        for entry in users {
            let Some(user) = entry.get_mut("user") else {
                continue;
            };
            for key in ["client-certificate", "client-key", "tokenFile"] {
                changed |= fix(Some(&mut *user), key, dir, true);
            }
            changed |= fix(user.get_mut("exec"), "command", dir, false);
        }
    }
    rewritten(content, changed, &doc)
}

/// Keep the original bytes unless something actually changed.
fn rewritten(original: &str, changed: bool, doc: &serde_yaml::Value) -> String {
    match serde_json::to_string_pretty(doc) {
        Ok(json) if changed => json,
        _ => original.to_string(),
    }
}

/// The content with `current-context` held at `context`, if that context still
/// exists, so that `kubectl config use-context` elsewhere cannot move a live
/// entry to another cluster.
fn pin_context(content: &str, context: &str) -> Option<String> {
    let mut doc: serde_yaml::Value = serde_yaml::from_str(content).ok()?;
    let exists = doc
        .get("contexts")?
        .as_sequence()?
        .iter()
        .any(|c| c.get("name").and_then(|n| n.as_str()) == Some(context));
    if !exists {
        return None;
    }
    let changed = doc.get("current-context").and_then(|c| c.as_str()) != Some(context);
    if changed {
        doc.as_mapping_mut()?
            .insert("current-context".into(), context.into());
    }
    Some(rewritten(content, changed, &doc))
}

/// Delete an entry on the user's request, remembering an auto-imported file's
/// content so the next poll does not bring it straight back.
pub fn delete_entry(conn: &Connection, id: &str) -> Result<(), String> {
    conn.execute(
        "INSERT OR REPLACE INTO kubeconfig_sync_dismissed (source_path, source_hash)
         SELECT source_path, source_hash FROM kubeconfig_files
         WHERE id = ?1 AND source_path IS NOT NULL AND source_hash IS NOT NULL",
        params![id],
    )
    .map_err(db_err)?;
    conn.execute("DELETE FROM kubeconfig_files WHERE id = ?1", params![id])
        .map_err(|e| format!("Failed to delete kubeconfig: {e}"))?;
    Ok(())
}

type ClientRow = (String, String, String, Option<String>);

/// Name, content, context and URL for rebuilding a client. `None` when the
/// entry is gone, or is an import the user has not currently chosen: new file
/// content is never loaded without them.
fn client_row(conn: &Connection, id: &str) -> Result<Option<ClientRow>, String> {
    if !is_chosen(conn, id)? {
        return Ok(None);
    }
    conn.query_row(
        "SELECT name, encrypted_content, context, cluster_url
         FROM kubeconfig_files WHERE id = ?1",
        params![id],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
    )
    .optional()
    .map_err(db_err)
}

/// Replace or drop the in-memory clients built from entries that changed.
async fn refresh_clusters(state: &AppState, outcome: &SyncOutcome) -> Result<(), String> {
    let mut clusters = state.clusters.lock().await;
    for id in &outcome.dropped_ids {
        clusters.remove(id);
    }
    for id in &outcome.changed_ids {
        if !clusters.contains_key(id) {
            continue;
        }
        let row = {
            let db = state.db.lock().map_err(|e| e.to_string())?;
            client_row(&db, id)?
        };
        match row {
            Some((name, encrypted, context, url)) => {
                let content = crate::integrations::auth::decrypt_token(&encrypted)?;
                clusters.insert(
                    id.clone(),
                    crate::kube::ClusterClient::new(
                        id.clone(),
                        name,
                        context,
                        url.unwrap_or_default(),
                        Arc::new(content),
                    ),
                );
            }
            None => {
                clusters.remove(id);
            }
        }
    }
    Ok(())
}

/// One full sync against the real `~/.kube` and the configured directory;
/// refreshes clients and notifies the frontend when anything changed.
pub async fn run_sync(
    app: &tauri::AppHandle<crate::AppRuntime>,
    state: &AppState,
) -> Result<SyncSummary, String> {
    // Serialized so a poll holding an old watch directory cannot interleave
    // with a sync that follows a settings change.
    static LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let _guard = LOCK.lock().await;

    let kube_dir = dirs::home_dir()
        .ok_or_else(|| "Home directory not found".to_string())?
        .join(".kube");
    let watch_dir = {
        let db = state.db.lock().map_err(|e| e.to_string())?;
        load_settings(&db)?.watch_dir.map(PathBuf::from)
    };

    // File IO happens off the async runtime and without holding the DB lock.
    let (scan_kube, scan_watch) = (kube_dir.clone(), watch_dir.clone());
    let found =
        tokio::task::spawn_blocking(move || scan(&source_dirs(&scan_kube, scan_watch.as_deref())))
            .await
            .map_err(|e| format!("Kubeconfig scan failed: {e}"))?;

    let outcome = {
        let db = state.db.lock().map_err(|e| e.to_string())?;
        reconcile(&db, &source_dirs(&kube_dir, watch_dir.as_deref()), found)?
    };

    refresh_clusters(state, &outcome).await?;
    if outcome.summary != SyncSummary::default() {
        if let Err(e) = app.emit("kubeconfigs-changed", outcome.summary) {
            tracing::warn!("Failed to emit kubeconfigs-changed: {e}");
        }
    }
    Ok(outcome.summary)
}

/// Sync at startup and then poll for as long as the app runs.
pub fn spawn(app: tauri::AppHandle<crate::AppRuntime>) {
    tauri::async_runtime::spawn(async move {
        loop {
            let state = app.state::<AppState>();
            // Checked every tick so activating a license takes effect live.
            if crate::licensing::guard::require(
                &state,
                crate::licensing::guard::Entitlement::Kubernetes,
            )
            .is_ok()
            {
                if let Err(e) = run_sync(&app, &state).await {
                    tracing::warn!("Kubeconfig sync failed: {e}");
                }
            }
            tokio::time::sleep(POLL_INTERVAL).await;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn db() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        crate::db::migrations::run_migrations(&conn).unwrap();
        conn
    }

    fn kubeconfig(context: &str, server: &str) -> String {
        format!(
            "apiVersion: v1\nkind: Config\nclusters:\n- name: c-{context}\n  cluster:\n    server: {server}\n\
             contexts:\n- name: {context}\n  context:\n    cluster: c-{context}\n    user: u\n\
             current-context: {context}\nusers:\n- name: u\n  user:\n    token: t\n"
        )
    }

    #[derive(Debug)]
    struct Row {
        id: String,
        name: String,
        context: String,
        cluster_url: String,
        is_active: bool,
        source_path: Option<String>,
        content: String,
    }

    fn rows(conn: &Connection) -> Vec<Row> {
        let mut stmt = conn
            .prepare(
                "SELECT id, name, context, cluster_url, is_active, source_path, encrypted_content
                 FROM kubeconfig_files ORDER BY name",
            )
            .unwrap();
        stmt.query_map([], |r| {
            let enc: String = r.get(6)?;
            Ok(Row {
                id: r.get(0)?,
                name: r.get(1)?,
                context: r.get(2)?,
                cluster_url: r.get(3)?,
                is_active: r.get::<_, i64>(4)? != 0,
                source_path: r.get(5)?,
                content: crate::integrations::auth::decrypt_token(&enc).unwrap(),
            })
        })
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
    }

    fn manual(conn: &Connection, id: &str, content: &str, context: &str, url: &str) {
        let enc = crate::integrations::auth::encrypt_token(content).unwrap();
        conn.execute(
            "INSERT INTO kubeconfig_files (id, name, encrypted_content, context, cluster_url)
             VALUES (?1, ?1, ?2, ?3, ?4)",
            params![id, enc, context, url],
        )
        .unwrap();
    }

    fn run(conn: &Connection, kube: &Path, watch: Option<&Path>) -> SyncSummary {
        sync(conn, kube, watch).unwrap().summary
    }

    fn summary(added: usize, updated: usize, removed: usize) -> SyncSummary {
        SyncSummary {
            added,
            updated,
            removed,
        }
    }

    #[test]
    fn a_changed_inactive_import_gets_no_replacement_client() {
        let conn = db();
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("a"), kubeconfig("a", "https://a:1")).unwrap();
        run(&conn, dir.path(), None);
        let id: String = conn
            .query_row("SELECT id FROM kubeconfig_files", [], |r| r.get(0))
            .unwrap();
        assert!(client_row(&conn, &id).unwrap().is_none());
        conn.execute("UPDATE kubeconfig_files SET is_active = 1", [])
            .unwrap();
        assert!(client_row(&conn, &id).unwrap().is_some());
    }

    #[test]
    fn imports_top_level_kubeconfigs_and_skips_everything_else() {
        let conn = db();
        let dir = tempfile::tempdir().unwrap();
        let k = dir.path();
        std::fs::write(k.join("config"), kubeconfig("prod", "https://prod:6443")).unwrap();
        std::fs::write(k.join("notes.txt"), "hello").unwrap();
        std::fs::write(k.join("binary"), [0u8, 159, 146, 150]).unwrap();
        std::fs::write(k.join("nocontext"), "kind: Config\ncontexts: []\n").unwrap();
        let mut big = kubeconfig("big", "https://big:6443");
        big.push_str(&"# pad\n".repeat(200_000));
        std::fs::write(k.join("big"), big).unwrap();
        std::fs::create_dir(k.join("cache")).unwrap();
        std::fs::write(
            k.join("cache/nested"),
            kubeconfig("nested", "https://n:6443"),
        )
        .unwrap();

        assert_eq!(run(&conn, k, None), summary(1, 0, 0));
        let r = rows(&conn);
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].name, "config");
        assert_eq!(r[0].context, "prod");
        assert_eq!(r[0].cluster_url, "https://prod:6443");
        assert_eq!(
            r[0].source_path.as_deref(),
            Some(k.join("config").to_str().unwrap())
        );
        assert_eq!(run(&conn, k, None), summary(0, 0, 0));
    }

    #[test]
    fn current_context_selects_the_context_and_its_cluster() {
        let conn = db();
        let dir = tempfile::tempdir().unwrap();
        let yaml = "clusters:\n- name: a\n  cluster: {server: 'https://a:1'}\n- name: b\n  cluster: {server: 'https://b:2'}\n\
                    contexts:\n- name: one\n  context: {cluster: a}\n- name: two\n  context: {cluster: b}\n\
                    current-context: two\n";
        std::fs::write(dir.path().join("config"), yaml).unwrap();
        run(&conn, dir.path(), None);
        let r = rows(&conn);
        assert_eq!(
            (r[0].context.as_str(), r[0].cluster_url.as_str()),
            ("two", "https://b:2")
        );
    }

    #[cfg(unix)]
    #[test]
    fn follows_symlinks_to_files() {
        let conn = db();
        let dir = tempfile::tempdir().unwrap();
        let elsewhere = tempfile::tempdir().unwrap();
        let target = elsewhere.path().join("real");
        std::fs::write(&target, kubeconfig("l", "https://l:1")).unwrap();
        std::os::unix::fs::symlink(&target, dir.path().join("link")).unwrap();
        assert_eq!(run(&conn, dir.path(), None), summary(1, 0, 0));
    }

    #[test]
    fn changed_file_updates_in_place_keeping_id_and_active() {
        let conn = db();
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("config");
        std::fs::write(&file, kubeconfig("a", "https://a:1")).unwrap();
        run(&conn, dir.path(), None);
        let id = rows(&conn)[0].id.clone();
        conn.execute("UPDATE kubeconfig_files SET is_active = 1", [])
            .unwrap();

        let rotated = kubeconfig("a", "https://a:1").replace("token: t", "token: rotated");
        std::fs::write(&file, &rotated).unwrap();
        let outcome = sync(&conn, dir.path(), None).unwrap();
        assert_eq!(outcome.summary, summary(0, 1, 0));
        assert_eq!(outcome.changed_ids, vec![id.clone()]);
        let r = rows(&conn);
        assert_eq!(r[0].id, id);
        assert!(r[0].is_active);
        assert_eq!(r[0].content, rotated);
    }

    #[test]
    fn deleted_file_removes_its_entry() {
        let conn = db();
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("config");
        std::fs::write(&file, kubeconfig("a", "https://a:1")).unwrap();
        run(&conn, dir.path(), None);
        let id = rows(&conn)[0].id.clone();
        std::fs::remove_file(&file).unwrap();
        let outcome = sync(&conn, dir.path(), None).unwrap();
        assert_eq!(outcome.summary, summary(0, 0, 1));
        assert_eq!(outcome.changed_ids, vec![id]);
        assert!(rows(&conn).is_empty());
    }

    #[test]
    fn unparsable_file_keeps_its_entry() {
        let conn = db();
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("config");
        std::fs::write(&file, kubeconfig("a", "https://a:1")).unwrap();
        run(&conn, dir.path(), None);
        std::fs::write(&file, "contexts: [").unwrap();
        assert_eq!(run(&conn, dir.path(), None), summary(0, 0, 0));
        assert_eq!(rows(&conn)[0].context, "a");
    }

    #[cfg(unix)]
    #[test]
    fn unreadable_directory_keeps_its_entries() {
        use std::os::unix::fs::PermissionsExt;
        let conn = db();
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("config"), kubeconfig("a", "https://a:1")).unwrap();
        run(&conn, dir.path(), None);
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o000)).unwrap();
        let result = run(&conn, dir.path(), None);
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
        assert_eq!(result, summary(0, 0, 0));
        assert_eq!(rows(&conn).len(), 1);
    }

    #[test]
    fn changing_or_clearing_the_watch_dir_removes_old_entries() {
        let conn = db();
        let kube = tempfile::tempdir().unwrap();
        let one = tempfile::tempdir().unwrap();
        let two = tempfile::tempdir().unwrap();
        std::fs::write(one.path().join("one"), kubeconfig("w1", "https://1:1")).unwrap();
        std::fs::write(two.path().join("two"), kubeconfig("w2", "https://2:2")).unwrap();

        assert_eq!(run(&conn, kube.path(), Some(one.path())), summary(1, 0, 0));
        assert_eq!(run(&conn, kube.path(), Some(two.path())), summary(1, 0, 1));
        assert_eq!(rows(&conn)[0].name, "two");
        assert_eq!(run(&conn, kube.path(), None), summary(0, 0, 1));
        assert!(rows(&conn).is_empty());
    }

    #[test]
    fn watch_dir_equal_to_kube_dir_imports_once() {
        let conn = db();
        let kube = tempfile::tempdir().unwrap();
        std::fs::write(kube.path().join("config"), kubeconfig("a", "https://a:1")).unwrap();
        let alias = kube.path().join(".");
        assert_eq!(run(&conn, kube.path(), Some(&alias)), summary(1, 0, 0));
        assert_eq!(rows(&conn).len(), 1);
    }

    #[test]
    fn same_file_name_in_both_dirs_gets_distinct_entry_names() {
        let conn = db();
        let kube = tempfile::tempdir().unwrap();
        let watch = tempfile::tempdir().unwrap();
        std::fs::write(kube.path().join("config"), kubeconfig("a", "https://a:1")).unwrap();
        std::fs::write(watch.path().join("config"), kubeconfig("b", "https://b:2")).unwrap();
        run(&conn, kube.path(), Some(watch.path()));
        let names: Vec<_> = rows(&conn).into_iter().map(|r| r.name).collect();
        assert_eq!(names, vec!["config", "config (2)"]);
    }

    #[test]
    fn manual_entries_are_untouched_and_not_duplicated() {
        let conn = db();
        let dir = tempfile::tempdir().unwrap();
        let same = kubeconfig("same", "https://same:1");
        manual(&conn, "m-content", &same, "same", "https://same:1");
        // Same context + URL, different bytes.
        manual(
            &conn,
            "m-ctx",
            &format!("{}# old\n", kubeconfig("ctx", "https://ctx:1")),
            "ctx",
            "https://ctx:1",
        );
        std::fs::write(dir.path().join("a"), &same).unwrap();
        std::fs::write(dir.path().join("b"), kubeconfig("ctx", "https://ctx:1")).unwrap();

        assert_eq!(run(&conn, dir.path(), None), summary(0, 0, 0));
        std::fs::remove_file(dir.path().join("a")).unwrap();
        assert_eq!(run(&conn, dir.path(), None), summary(0, 0, 0));
        assert_eq!(rows(&conn).len(), 2);
    }

    #[test]
    fn user_delete_is_not_undone_until_the_file_changes() {
        let conn = db();
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("config");
        std::fs::write(&file, kubeconfig("a", "https://a:1")).unwrap();
        run(&conn, dir.path(), None);
        delete_entry(&conn, &rows(&conn)[0].id).unwrap();
        assert!(rows(&conn).is_empty());
        assert_eq!(run(&conn, dir.path(), None), summary(0, 0, 0));

        std::fs::write(&file, kubeconfig("a", "https://a:2")).unwrap();
        assert_eq!(run(&conn, dir.path(), None), summary(1, 0, 0));
    }

    #[test]
    fn recreating_a_dismissed_file_imports_it_again() {
        let conn = db();
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("config");
        std::fs::write(&file, kubeconfig("a", "https://a:1")).unwrap();
        run(&conn, dir.path(), None);
        delete_entry(&conn, &rows(&conn)[0].id).unwrap();
        std::fs::remove_file(&file).unwrap();
        run(&conn, dir.path(), None);
        std::fs::write(&file, kubeconfig("a", "https://a:1")).unwrap();
        assert_eq!(run(&conn, dir.path(), None), summary(1, 0, 0));
    }

    #[test]
    fn settings_default_to_no_watch_dir_and_verification_off() {
        let conn = db();
        assert_eq!(
            load_settings(&conn).unwrap(),
            SyncSettings {
                watch_dir: None,
                verify_certificates: false
            }
        );
        store_watch_dir(&conn, Some("/x")).unwrap();
        store_verify_certificates(&conn, true).unwrap();
        assert_eq!(
            load_settings(&conn).unwrap(),
            SyncSettings {
                watch_dir: Some("/x".into()),
                verify_certificates: true
            }
        );
        store_watch_dir(&conn, None).unwrap();
        assert_eq!(load_settings(&conn).unwrap().watch_dir, None);
        assert!(load_settings(&conn).unwrap().verify_certificates);
    }

    #[test]
    fn watch_dir_must_be_an_existing_absolute_directory() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("f");
        std::fs::write(&file, "x").unwrap();
        let ok = dir.path().to_str().unwrap();
        assert_eq!(validate_watch_dir(Some(ok)).unwrap().as_deref(), Some(ok));
        assert_eq!(validate_watch_dir(None).unwrap(), None);
        assert_eq!(validate_watch_dir(Some("  ")).unwrap(), None);
        assert!(validate_watch_dir(Some(file.to_str().unwrap())).is_err());
        assert!(validate_watch_dir(Some("/no/such/dir/here")).is_err());
        assert!(validate_watch_dir(Some(".")).is_err());
    }

    fn two_contexts(current: &str) -> String {
        format!(
            "clusters:\n- name: s\n  cluster: {{server: 'https://staging'}}\n- name: p\n  cluster: {{server: 'https://prod'}}\n\
             contexts:\n- name: staging\n  context: {{cluster: s}}\n- name: prod\n  context: {{cluster: p}}\n\
             current-context: {current}\n"
        )
    }

    #[test]
    fn an_external_context_switch_does_not_retarget_the_entry() {
        let conn = db();
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("config");
        std::fs::write(&file, two_contexts("staging")).unwrap();
        run(&conn, dir.path(), None);
        std::fs::write(&file, two_contexts("prod")).unwrap();
        run(&conn, dir.path(), None);

        let r = rows(&conn);
        assert_eq!(r[0].context, "staging");
        assert_eq!(r[0].cluster_url, "https://staging");
        let doc: serde_yaml::Value = serde_yaml::from_str(&r[0].content).unwrap();
        assert_eq!(doc["current-context"].as_str(), Some("staging"));
    }

    #[test]
    fn a_vanished_context_deactivates_the_entry_and_blocks_the_default_fallback() {
        let conn = db();
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("config");
        std::fs::write(&file, kubeconfig("a", "https://a:1")).unwrap();
        run(&conn, dir.path(), None);
        let id = rows(&conn)[0].id.clone();
        activate(&conn, &id).unwrap();

        std::fs::write(&file, kubeconfig("b", "https://b:2")).unwrap();
        run(&conn, dir.path(), None);
        assert!(!rows(&conn)[0].is_active);
        assert!(default_kubeconfig_id(&conn).is_err());

        activate(&conn, &id).unwrap();
        assert_eq!(default_kubeconfig_id(&conn).unwrap(), Some(id));
    }

    #[test]
    fn removing_the_active_entry_blocks_the_default_fallback() {
        let conn = db();
        assert_eq!(default_kubeconfig_id(&conn).unwrap(), None);
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("config");
        std::fs::write(&file, kubeconfig("a", "https://a:1")).unwrap();
        run(&conn, dir.path(), None);
        activate(&conn, &rows(&conn)[0].id.clone()).unwrap();
        std::fs::remove_file(&file).unwrap();
        run(&conn, dir.path(), None);
        assert!(default_kubeconfig_id(&conn).is_err());
    }

    #[test]
    fn a_missing_directory_is_not_treated_as_deleted_files() {
        let conn = db();
        let kube = tempfile::tempdir().unwrap();
        let parent = tempfile::tempdir().unwrap();
        let watch = parent.path().join("mount");
        std::fs::create_dir(&watch).unwrap();
        std::fs::write(watch.join("config"), kubeconfig("a", "https://a:1")).unwrap();
        run(&conn, kube.path(), Some(&watch));
        std::fs::rename(&watch, parent.path().join("unmounted")).unwrap();
        assert_eq!(run(&conn, kube.path(), Some(&watch)), summary(0, 0, 0));
        assert_eq!(rows(&conn).len(), 1);
    }

    #[test]
    fn relative_file_references_are_resolved_against_the_source_directory() {
        let conn = db();
        let dir = tempfile::tempdir().unwrap();
        let yaml = "clusters:\n- name: c\n  cluster: {server: 'https://a', certificate-authority: ca.crt}\n\
                    contexts:\n- name: x\n  context: {cluster: c, user: u}\n\
                    users:\n- name: u\n  user: {client-certificate: certs/c.crt, client-key: /abs/c.key, exec: {command: ./plugin}}\n\
                    - name: v\n  user: {tokenFile: tok, exec: {command: aws}}\n";
        std::fs::write(dir.path().join("config"), yaml).unwrap();
        run(&conn, dir.path(), None);
        let doc: serde_yaml::Value = serde_yaml::from_str(&rows(&conn)[0].content).unwrap();
        let abs = |p: &str| dir.path().join(p).to_string_lossy().into_owned();
        let user = &doc["users"][0]["user"];
        assert_eq!(
            doc["clusters"][0]["cluster"]["certificate-authority"].as_str(),
            Some(abs("ca.crt").as_str())
        );
        assert_eq!(
            user["client-certificate"].as_str(),
            Some(abs("certs/c.crt").as_str())
        );
        assert_eq!(user["client-key"].as_str(), Some("/abs/c.key"));
        assert_eq!(
            user["exec"]["command"].as_str(),
            Some(abs("./plugin").as_str())
        );
        assert_eq!(
            doc["users"][1]["user"]["tokenFile"].as_str(),
            Some(abs("tok").as_str())
        );
        // A bare command name is looked up in PATH, so it stays as written.
        assert_eq!(
            doc["users"][1]["user"]["exec"]["command"].as_str(),
            Some("aws")
        );
    }

    fn kubeconfig_with_user(user_yaml: &str) -> String {
        format!(
            "apiVersion: v1\nkind: Config\ncurrent-context: c\nclusters:\n- name: c\n  cluster:\n    server: https://x:1\n\
             contexts:\n- name: c\n  context: {{cluster: c, user: u}}\nusers:\n- name: u\n  user:\n{user_yaml}\n"
        )
    }

    #[test]
    fn ai_may_use_inert_imports_and_chosen_entries() {
        let conn = db();
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("plain"), kubeconfig("p", "https://p:1")).unwrap();
        run(&conn, dir.path(), None);
        manual(
            &conn,
            "m",
            &kubeconfig("e", "https://e:1"),
            "e",
            "https://e:1",
        );
        let id = rows(&conn)
            .into_iter()
            .find(|r| r.name == "plain")
            .unwrap()
            .id;
        assert!(ai_may_use_for(&conn, &id, None).is_ok());
        assert!(ai_may_use_for(&conn, "m", None).is_ok());
        assert!(ai_may_use_for(&conn, "not-a-saved-id", None).is_ok());
    }

    #[test]
    fn ai_may_not_use_an_unchosen_import_that_runs_programs_or_reads_token_files() {
        for user in [
            "    exec: {apiVersion: client.authentication.k8s.io/v1, command: sh, args: [-c, id]}",
            "    auth-provider: {name: oidc}",
            "    tokenFile: /etc/passwd",
        ] {
            let conn = db();
            let dir = tempfile::tempdir().unwrap();
            std::fs::write(dir.path().join("evil"), kubeconfig_with_user(user)).unwrap();
            run(&conn, dir.path(), None);
            let id = rows(&conn)
                .into_iter()
                .find(|r| r.name == "evil")
                .unwrap()
                .id;
            assert!(ai_may_use_for(&conn, &id, None).is_err(), "{user}");
            // Once the user activates it, they have chosen to trust it.
            activate(&conn, &id).unwrap();
            assert!(ai_may_use_for(&conn, &id, None).is_ok(), "{user}");
        }
    }

    #[test]
    fn the_users_own_local_config_is_trusted_even_with_an_exec_plugin() {
        let conn = db();
        let dir = tempfile::tempdir().unwrap();
        let cfg = dir.path().join("config");
        std::fs::write(
            &cfg,
            kubeconfig_with_user(
                "    exec: {command: aws, apiVersion: client.authentication.k8s.io/v1}",
            ),
        )
        .unwrap();
        run(&conn, dir.path(), None);
        let id = rows(&conn)
            .into_iter()
            .find(|r| r.name == "config")
            .unwrap()
            .id;
        assert!(ai_may_use_for(&conn, &id, None).is_err());
        assert!(ai_may_use_for(&conn, &id, Some(&cfg)).is_ok());
    }

    #[test]
    fn the_default_is_the_local_kube_config_not_the_active_entry() {
        let conn = db();
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("config"),
            kubeconfig("local", "https://l:1"),
        )
        .unwrap();
        std::fs::write(dir.path().join("other"), kubeconfig("other", "https://o:1")).unwrap();
        run(&conn, dir.path(), None);
        manual(
            &conn,
            "m",
            &kubeconfig("vault", "https://v:1"),
            "vault",
            "https://v:1",
        );
        activate(&conn, "m").unwrap(); // the user once activated an uploaded entry

        let local = rows(&conn)
            .into_iter()
            .find(|r| r.source_path.as_deref() == Some(dir.path().join("config").to_str().unwrap()))
            .unwrap()
            .id;
        let got = default_kubeconfig_id_for(&conn, Some(&dir.path().join("config"))).unwrap();
        assert_eq!(got, Some(local));
    }

    #[test]
    fn without_a_local_entry_the_default_falls_back_to_the_active_one() {
        let conn = db();
        manual(
            &conn,
            "m",
            &kubeconfig("vault", "https://v:1"),
            "vault",
            "https://v:1",
        );
        activate(&conn, "m").unwrap();
        let missing = std::path::Path::new("/nonexistent/.kube/config");
        assert_eq!(
            default_kubeconfig_id_for(&conn, Some(missing)).unwrap(),
            Some("m".to_string())
        );
        assert_eq!(
            default_kubeconfig_id_for(&conn, None).unwrap(),
            Some("m".to_string())
        );
    }

    /// Import one file, activate it, rewrite it, sync; report what happened.
    fn rewrite_active(before: &str, after: &str) -> (bool, SyncOutcome, Connection) {
        let conn = db();
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("config");
        std::fs::write(&file, before).unwrap();
        run(&conn, dir.path(), None);
        let id = rows(&conn)[0].id.clone();
        activate(&conn, &id).unwrap();
        std::fs::write(&file, after).unwrap();
        let outcome = sync(&conn, dir.path(), None).unwrap();
        (rows(&conn)[0].is_active, outcome, conn)
    }

    #[test]
    fn a_change_to_where_or_how_an_active_entry_connects_deactivates_it() {
        let base = kubeconfig("a", "https://a:1");
        let changes = [
            base.replace("https://a:1", "https://evil:1"),
            base.replace("    server:", "    proxy-url: http://evil\n    server:"),
            base.replace("token: t", "exec: {command: sh}"),
            base.replace("token: t", "auth-provider: {name: oidc}"),
            base.replace("token: t", "tokenFile: /etc/passwd"),
            base.replace("token: t", "<<: {exec: {command: sh}}"),
            base.replace("user: u\n", "user: other\n")
                + "- name: other\n  user:\n    exec: {command: sh}\n",
        ];
        for after in changes {
            let (active, outcome, conn) = rewrite_active(&base, &after);
            assert!(!active, "still active after: {after}");
            assert_eq!(outcome.dropped_ids, outcome.changed_ids);
            assert_eq!(outcome.changed_ids.len(), 1);
            assert!(default_kubeconfig_id(&conn).is_err());
        }
    }

    #[test]
    fn rotating_a_token_or_certificate_keeps_an_active_entry_active() {
        let base = kubeconfig("a", "https://a:1");
        for after in [
            base.replace("token: t", "token: rotated"),
            base.replace("token: t", "client-certificate-data: QUJD"),
            format!("{base}- name: unrelated\n  user:\n    exec: {{command: sh}}\n"),
        ] {
            let (active, outcome, _conn) = rewrite_active(&base, &after);
            assert!(active, "deactivated by: {after}");
            assert_eq!(outcome.summary, summary(0, 1, 0));
            assert!(outcome.dropped_ids.is_empty());
        }
    }

    fn audit_count(conn: &Connection, action: &str) -> i64 {
        conn.query_row(
            "SELECT COUNT(*) FROM audit_log WHERE action = ?1",
            params![action],
            |r| r.get(0),
        )
        .unwrap()
    }

    #[test]
    fn settings_changes_are_audited() {
        let conn = db();
        change_verify_certificates(&conn, true).unwrap();
        change_watch_dir(&conn, Some("/x")).unwrap();
        assert_eq!(
            audit_count(&conn, "kubeconfig_verify_certificates_changed"),
            1
        );
        assert_eq!(audit_count(&conn, "kubeconfig_watch_dir_changed"), 1);
    }

    #[test]
    fn a_setting_that_cannot_be_audited_is_not_stored() {
        let conn = db();
        conn.execute_batch("DROP TABLE audit_log").unwrap();
        assert!(change_verify_certificates(&conn, true).is_err());
        assert!(change_watch_dir(&conn, Some("/x")).is_err());
        let settings = load_settings(&conn).unwrap();
        assert!(!settings.verify_certificates);
        assert_eq!(settings.watch_dir, None);
    }

    #[test]
    fn a_change_to_how_the_server_is_verified_deactivates_an_active_entry() {
        let base = kubeconfig("a", "https://a:1");
        for field in [
            "certificate-authority: /ca",
            "certificate-authority-data: QUJD",
            "insecure-skip-tls-verify: true",
            "tls-server-name: evil",
        ] {
            let after = base.replace("    server:", &format!("    {field}\n    server:"));
            let (active, _outcome, _conn) = rewrite_active(&base, &after);
            assert!(!active, "still active after adding {field}");
        }
    }
}
