//! Forensic evidence: targets, collections and the stored archives.
//! Collecting needs the Agentic license and the user's approval. Listing,
//! viewing and downloading what was already collected need neither.

use crate::collect::artifacts::Collection;
use crate::collect::ssh::{self, ConnectError};
use crate::collect::{results, service, store};
use crate::licensing::guard::{self, Entitlement};
use crate::state::AppState;
use serde::Serialize;
use std::path::{Path, PathBuf};
use tauri::{Manager, State};

/// The most of one result file shown in the app.
const VIEW_BYTES: u64 = 2 * 1024 * 1024;

fn validate_request(
    collections: &[String],
    reason: &str,
) -> Result<(Vec<Collection>, String), String> {
    let mut chosen = Vec::new();
    for name in collections {
        let collection =
            Collection::parse(name).ok_or_else(|| format!("Unknown collection '{name}'"))?;
        if !chosen.contains(&collection) {
            chosen.push(collection);
        }
    }
    if chosen.is_empty() {
        return Err("Choose at least one thing to collect".into());
    }
    // Shown in the approval dialog, so it stays on one plain line.
    let reason = reason
        .split(|c: char| c.is_whitespace() || c.is_control())
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    if reason.is_empty() || reason.len() > 500 {
        return Err("Give a reason of up to 500 characters".into());
    }
    Ok((chosen, reason))
}

fn approval_text(connection: &str, collections: &[Collection], reason: &str) -> String {
    let names: Vec<&str> = collections.iter().map(|c| c.name()).collect();
    format!(
        "Collect forensic evidence from {connection}\nCollect: {}\nReason: {reason}",
        names.join(", ")
    )
}

#[derive(Debug, Serialize)]
pub struct ConnectionTest {
    /// `ok`, `unknown_host`, `changed_key` or `failed`.
    pub status: &'static str,
    /// The saved target the result is about: the jump host, if that failed.
    pub target_id: String,
    pub fingerprint: Option<String>,
    pub message: String,
}

fn test_result(target_id: &str, outcome: Result<(), ConnectError>) -> ConnectionTest {
    let (status, fingerprint, message) = match outcome {
        Ok(()) => ("ok", None, "Connected and signed in".to_string()),
        Err(error) => {
            let message = error.to_string();
            match error {
                ConnectError::UnknownHost { fingerprint } => {
                    ("unknown_host", Some(fingerprint), message)
                }
                ConnectError::ChangedKey(_) => ("changed_key", None, message),
                ConnectError::Failed(_) => ("failed", None, message),
            }
        }
    };
    ConnectionTest {
        status,
        target_id: target_id.to_string(),
        fingerprint,
        message,
    }
}

fn known_hosts() -> PathBuf {
    dirs::home_dir()
        .unwrap_or_default()
        .join(".ssh/known_hosts")
}

/// Set for the web image; the desktop app carries them as resources.
fn binaries_dir(app: &tauri::AppHandle<crate::AppRuntime>) -> Result<PathBuf, String> {
    if let Some(dir) = std::env::var_os("TRCAA_VELOCIRAPTOR_DIR") {
        return Ok(PathBuf::from(dir));
    }
    app.path()
        .resource_dir()
        .map(|dir| dir.join("resources/velociraptor"))
        .map_err(|e| format!("Cannot find the collector files: {e}"))
}

fn lock(state: &AppState) -> Result<std::sync::MutexGuard<'_, rusqlite::Connection>, String> {
    state.db.lock().map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn list_evidence_targets(
    state: State<'_, AppState>,
) -> Result<Vec<store::Target>, String> {
    store::list_targets(&*lock(&state)?)
}

#[tauri::command]
pub async fn save_evidence_target(
    target: store::TargetInput,
    state: State<'_, AppState>,
) -> Result<String, String> {
    guard::require(&state, Entitlement::Agentic)?;
    store::save_target(&*lock(&state)?, &target)
}

#[tauri::command]
pub async fn delete_evidence_target(
    target_id: String,
    state: State<'_, AppState>,
) -> Result<(), String> {
    guard::require(&state, Entitlement::Agentic)?;
    store::delete_target(&*lock(&state)?, &target_id)
}

/// Connect and sign in, without running anything.
#[tauri::command]
pub async fn test_evidence_target(
    target_id: String,
    state: State<'_, AppState>,
) -> Result<ConnectionTest, String> {
    guard::require(&state, Entitlement::Agentic)?;
    let (to, jump_id) = {
        let conn = lock(&state)?;
        let jump_id = store::list_targets(&conn)?
            .into_iter()
            .find(|t| t.id == target_id)
            .and_then(|t| t.jump_target_id);
        (store::login(&conn, &target_id)?, jump_id)
    };
    tokio::task::spawn_blocking(move || {
        let known = known_hosts();
        // The jump host first, so a fingerprint is never pinned to the wrong one.
        if let (Some(jump), Some(jump_id)) = (&to.jump, &jump_id) {
            if let Err(e) = ssh::connect(jump, None, &known) {
                return test_result(jump_id, Err(e));
            }
        }
        test_result(
            &target_id,
            ssh::connect(&to.target, to.jump.as_ref(), &known).map(|_| ()),
        )
    })
    .await
    .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn confirm_evidence_host_key(
    target_id: String,
    fingerprint: String,
    state: State<'_, AppState>,
) -> Result<(), String> {
    guard::require(&state, Entitlement::Agentic)?;
    store::confirm_host_key(&*lock(&state)?, &target_id, &fingerprint)
}

#[tauri::command]
pub async fn forget_evidence_host_key(
    target_id: String,
    state: State<'_, AppState>,
) -> Result<(), String> {
    guard::require(&state, Entitlement::Agentic)?;
    store::forget_host_key(&*lock(&state)?, &target_id)
}

#[tauri::command]
pub async fn collect_evidence(
    issue_id: String,
    target_id: String,
    collections: Vec<String>,
    reason: String,
    app: tauri::AppHandle<crate::AppRuntime>,
    state: State<'_, AppState>,
) -> Result<store::Record, String> {
    guard::require(&state, Entitlement::Agentic)?;
    if !store::is_locked() {
        return Err("The evidence folder is not available; restart TRCAA".into());
    }
    let (collections, reason) = validate_request(&collections, &reason)?;
    let binaries = binaries_dir(&app)?;
    let approved = store::login(&*lock(&state)?, &target_id)?.describe();
    let text = approval_text(&approved, &collections, &reason);
    let classification = crate::shell::classifier::ClassificationResult {
        tier: crate::shell::classifier::CommandTier::Tier2,
        components: Vec::new(),
        escalating: Vec::new(),
        reasoning: "Uploads the Velociraptor collector, runs it and removes it".to_string(),
        risk_factors: Vec::new(),
    };
    if !crate::shell::executor::request_approval(&text, &classification, &app, &state).await? {
        return Err("The collection was not approved".into());
    }
    let db = state.db.clone();
    let data_dir = state.app_data_dir.clone();
    tokio::task::spawn_blocking(move || {
        let job = service::Job {
            issue_id: &issue_id,
            target_id: &target_id,
            collections: &collections,
            reason: &reason,
            approved: &approved,
        };
        service::run(&db, &data_dir, &binaries, &known_hosts(), &job)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn list_evidence(
    issue_id: String,
    state: State<'_, AppState>,
) -> Result<Vec<store::Record>, String> {
    store::list_collections(&*lock(&state)?, &issue_id)
}

/// Write the user's copy to the path they chose.
#[tauri::command]
pub async fn export_evidence(
    collection_id: String,
    path: String,
    state: State<'_, AppState>,
) -> Result<(), String> {
    // The web server recognises the copy by this name.
    let expected = format!("evidence-{collection_id}.zip");
    if cfg!(feature = "web") && Path::new(&path).file_name() != Some(expected.as_ref()) {
        return Err(format!("Save this archive as {expected}"));
    }
    if cfg!(feature = "web") && !in_web_files(&state.app_data_dir, Path::new(&path)) {
        return Err("The copy can only be written to the download folder".into());
    }
    let db = state.db.clone();
    let data_dir = state.app_data_dir.clone();
    tokio::task::spawn_blocking(move || {
        let key = crate::integrations::auth::evidence_key()?;
        export_to(&db, &data_dir, &collection_id, Path::new(&path), &key)
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Where the web server keeps downloads, the only place it cleans up.
fn in_web_files(data_dir: &Path, path: &Path) -> bool {
    let root = data_dir.join("web-files").canonicalize();
    let folder = path.parent().and_then(|p| p.canonicalize().ok());
    match (root, folder) {
        (Ok(root), Some(folder)) => folder.parent() == Some(root.as_path()),
        _ => false,
    }
}

/// A failed export leaves no file behind, and an existing one untouched.
fn export_to(
    db: &std::sync::Mutex<rusqlite::Connection>,
    data_dir: &Path,
    id: &str,
    path: &Path,
    key: &[u8; 32],
) -> Result<(), String> {
    let folder = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .ok_or("Choose where to save the copy")?;
    // Named so the web server can clear one left half written.
    let mut copy = tempfile::Builder::new()
        .prefix(crate::collect::store::EXPORT_PREFIX)
        .tempfile_in(folder)
        .map_err(|e| format!("Could not save the copy: {e}"))?;
    store::export(db, data_dir, id, &mut copy, key)?;
    copy.persist(path)
        .map_err(|e| format!("Could not save the copy: {e}"))?;
    // In the web edition the user has it only once the browser fetches it.
    if !cfg!(feature = "web") {
        store::record_download(&*db.lock().map_err(|e| e.to_string())?, id)?;
    }
    Ok(())
}

async fn archive(
    collection_id: String,
    state: &AppState,
) -> Result<tempfile::NamedTempFile, String> {
    let db = state.db.clone();
    let data_dir = state.app_data_dir.clone();
    tokio::task::spawn_blocking(move || {
        let key = crate::integrations::auth::evidence_key()?;
        store::unsealed(&db, &data_dir, &collection_id, &key)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn list_evidence_files(
    collection_id: String,
    state: State<'_, AppState>,
) -> Result<Vec<results::Entry>, String> {
    let plain = archive(collection_id, &state).await?;
    results::list(plain.as_file())
}

#[tauri::command]
pub async fn read_evidence_file(
    collection_id: String,
    name: String,
    state: State<'_, AppState>,
) -> Result<String, String> {
    let plain = archive(collection_id, &state).await?;
    results::read(plain.as_file(), &name, VIEW_BYTES)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn a_request_names_known_collections_once_and_gives_a_reason() {
        let (collections, reason) = validate_request(
            &names(&["processes", "network", "processes"]),
            " odd\u{1b}\nPID ",
        )
        .unwrap();
        assert_eq!(collections, [Collection::Processes, Collection::Network]);
        assert_eq!(reason, "odd PID");
        for (collections, reason) in [
            (names(&[]), "why".to_string()),
            (names(&["shell"]), "why".to_string()),
            (names(&["system"]), "  \n".to_string()),
            (names(&["system"]), "x".repeat(501)),
        ] {
            assert!(validate_request(&collections, &reason).is_err(), "{reason}");
        }
    }

    #[test]
    fn the_approval_says_who_what_and_why() {
        let text = approval_text(
            "ops@web.example:22 using sudo",
            &[Collection::System, Collection::Logins],
            "odd login",
        );
        for part in [
            "ops@web.example:22 using sudo",
            "system, logins",
            "odd login",
        ] {
            assert!(text.contains(part), "{part}: {text}");
        }
    }

    #[test]
    fn a_connection_result_says_which_fingerprint_to_confirm() {
        let unknown = test_result(
            "t1",
            Err(ConnectError::UnknownHost {
                fingerprint: "SHA256:abc".into(),
            }),
        );
        assert_eq!(unknown.status, "unknown_host");
        assert_eq!(unknown.target_id, "t1");
        assert_eq!(unknown.fingerprint.as_deref(), Some("SHA256:abc"));
        assert_eq!(test_result("t1", Ok(())).status, "ok");
        let changed = test_result("t1", Err(ConnectError::ChangedKey("changed".into())));
        assert_eq!(changed.status, "changed_key");
        assert_eq!(changed.fingerprint, None);
    }

    #[test]
    fn a_failed_export_leaves_no_file_and_touches_none() {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        crate::db::migrations::run_migrations(&conn).unwrap();
        let db = std::sync::Mutex::new(conn);
        let dir = tempfile::tempdir().unwrap();
        let existing = dir.path().join("copy.zip");
        std::fs::write(&existing, b"mine").unwrap();
        let id = uuid::Uuid::now_v7().to_string();
        assert!(export_to(&db, dir.path(), &id, &existing, &[0; 32]).is_err());
        assert_eq!(std::fs::read(&existing).unwrap(), b"mine");
        let new = dir.path().join("new.zip");
        assert!(export_to(&db, dir.path(), &id, &new, &[0; 32]).is_err());
        assert!(!new.exists());
    }

    #[test]
    fn a_save_that_fails_does_not_count_as_a_download() {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        crate::db::migrations::run_migrations(&conn).unwrap();
        conn.execute("INSERT INTO issues (id, title) VALUES ('i1', 't')", [])
            .unwrap();
        let dir = tempfile::tempdir().unwrap();
        let id = store::start_collection(&conn, "i1", "t", "h", &["system"], "why").unwrap();
        let archive = tempfile::NamedTempFile::new().unwrap();
        let sealed = store::seal_archive(dir.path(), &id, archive.path(), &[1; 32]).unwrap();
        store::finish_collection(&conn, dir.path(), &id, &sealed, "complete", "{}").unwrap();
        let db = std::sync::Mutex::new(conn);
        let downloaded = || {
            store::collection(&db.lock().unwrap(), &id)
                .unwrap()
                .downloaded_at
        };
        // The destination is a folder, so the final step fails.
        let folder = dir.path().join("taken");
        std::fs::create_dir(&folder).unwrap();
        assert!(export_to(&db, dir.path(), &id, &folder, &[1; 32]).is_err());
        assert_eq!(downloaded(), None);
        export_to(&db, dir.path(), &id, &dir.path().join("ok.zip"), &[1; 32]).unwrap();
        // The web edition records it when the browser fetches the file.
        assert_eq!(downloaded().is_some(), !cfg!(feature = "web"));
    }

    #[test]
    fn only_approving_needs_a_license_and_remembering_needs_kubernetes() {
        use crate::commands::shell::approval_licenses;
        use Entitlement::*;
        assert!(approval_licenses("deny").is_empty());
        assert!(approval_licenses("allow_once").contains(&Agentic));
        assert_eq!(approval_licenses("allow_session"), [Kubernetes]);
        assert_eq!(approval_licenses("allow_always"), [Kubernetes]);
    }

    #[test]
    fn a_web_copy_can_only_be_written_to_the_download_folder() {
        let dir = tempfile::tempdir().unwrap();
        let inside = dir.path().join("web-files").join("one");
        std::fs::create_dir_all(&inside).unwrap();
        assert!(in_web_files(dir.path(), &inside.join("evidence.zip")));
        for outside in [
            dir.path().join("evidence.zip"),
            dir.path().join("web-files").join("evidence.zip"),
            inside.join("..").join("..").join("evidence.zip"),
        ] {
            assert!(!in_web_files(dir.path(), &outside), "{outside:?}");
        }
    }
}
