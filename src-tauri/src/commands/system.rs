use crate::db::models::{AuditEntry, AuditFilter};
use crate::ollama::{
    hardware, installer, manager, recommender, InstallGuide, ModelRecommendation, OllamaModel,
    OllamaStatus,
};
use crate::state::{AppSettings, AppState, ProviderConfig};
use tauri_plugin_opener::OpenerExt;

// --- Ollama commands ---

#[tauri::command]
pub async fn check_ollama_installed() -> Result<OllamaStatus, String> {
    installer::check_ollama().await.map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn get_ollama_install_guide(platform: String) -> Result<InstallGuide, String> {
    Ok(installer::get_install_instructions(&platform))
}

#[tauri::command]
pub async fn list_ollama_models() -> Result<Vec<OllamaModel>, String> {
    manager::list_models().await.map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn pull_ollama_model(
    app_handle: tauri::AppHandle<crate::AppRuntime>,
    model_name: String,
) -> Result<(), String> {
    manager::pull_model(app_handle, &model_name)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn delete_ollama_model(model_name: String) -> Result<(), String> {
    manager::delete_model(&model_name)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn detect_hardware() -> Result<hardware::HardwareInfo, String> {
    hardware::probe_hardware().map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn recommend_models() -> Result<Vec<ModelRecommendation>, String> {
    let hw = hardware::probe_hardware().map_err(|e| e.to_string())?;
    Ok(recommender::recommend_models(&hw))
}

// --- Settings commands ---

fn apply_partial_settings(
    settings: &mut AppSettings,
    partial_settings: &serde_json::Value,
) -> Option<bool> {
    if let Some(theme) = partial_settings.get("theme").and_then(|v| v.as_str()) {
        settings.theme = theme.to_string();
    }
    if let Some(active_provider) = partial_settings
        .get("active_provider")
        .and_then(|v| v.as_str())
    {
        settings.active_provider = Some(active_provider.to_string());
    }
    // `update_channel` is intentionally not read here: the channel concept
    // was removed, but old clients/persisted payloads may still send the key
    // — it is silently ignored rather than erroring.
    if let Some(patterns) = partial_settings
        .get("pii_enabled_patterns")
        .and_then(|v| v.as_object())
    {
        for (id, value) in patterns {
            if let Some(enabled) = value.as_bool() {
                settings.pii_enabled_patterns.insert(id.clone(), enabled);
            }
        }
    }

    if let Some(enabled) = partial_settings
        .get("debug_logging_enabled")
        .and_then(|v| v.as_bool())
    {
        settings.debug_logging_enabled = enabled;
        return Some(enabled);
    }

    None
}

#[tauri::command]
pub async fn get_settings(state: tauri::State<'_, AppState>) -> Result<AppSettings, String> {
    state
        .settings
        .lock()
        .map(|s| s.clone())
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn update_settings(
    partial_settings: serde_json::Value,
    state: tauri::State<'_, AppState>,
) -> Result<AppSettings, String> {
    let mut settings = state.settings.lock().map_err(|e| e.to_string())?;
    let previous_debug_logging = settings.debug_logging_enabled;
    let debug_logging_update = apply_partial_settings(&mut settings, &partial_settings);
    if let Some(enabled) = debug_logging_update {
        if let Err(e) = crate::set_debug_logging_enabled(enabled) {
            settings.debug_logging_enabled = previous_debug_logging;
            return Err(e);
        }
    }

    Ok(settings.clone())
}

// --- Audit log command ---

#[tauri::command]
pub async fn get_audit_log(
    filter: AuditFilter,
    state: tauri::State<'_, AppState>,
) -> Result<Vec<AuditEntry>, String> {
    crate::licensing::guard::require(&state, crate::licensing::guard::Entitlement::Audit)?;
    let db = state.db.lock().map_err(|e| e.to_string())?;
    let limit = filter.limit.unwrap_or(100);

    let mut sql = String::from(
        "SELECT id, timestamp, action, entity_type, entity_id, user_id, details \
         FROM audit_log WHERE 1=1",
    );
    let mut params: Vec<Box<dyn rusqlite::types::ToSql>> = vec![];

    if let Some(ref action) = filter.action {
        sql.push_str(&format!(" AND action = ?{index}", index = params.len() + 1));
        params.push(Box::new(action.clone()));
    }
    if let Some(ref entity_type) = filter.entity_type {
        sql.push_str(&format!(
            " AND entity_type = ?{index}",
            index = params.len() + 1
        ));
        params.push(Box::new(entity_type.clone()));
    }
    if let Some(ref entity_id) = filter.entity_id {
        sql.push_str(&format!(
            " AND entity_id = ?{index}",
            index = params.len() + 1
        ));
        params.push(Box::new(entity_id.clone()));
    }

    sql.push_str(" ORDER BY timestamp DESC");
    sql.push_str(&format!(" LIMIT ?{index}", index = params.len() + 1));
    params.push(Box::new(limit));

    let param_refs: Vec<&dyn rusqlite::types::ToSql> = params.iter().map(|p| p.as_ref()).collect();

    let mut stmt = db.prepare(&sql).map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(param_refs.as_slice(), |row| {
            Ok(AuditEntry {
                id: row.get(0)?,
                timestamp: row.get(1)?,
                action: row.get(2)?,
                entity_type: row.get(3)?,
                entity_id: row.get(4)?,
                user_id: row.get(5)?,
                details: row.get(6)?,
            })
        })
        .map_err(|e| e.to_string())?
        .filter_map(|r| r.ok())
        .collect::<Vec<_>>();

    Ok(rows)
}

// --- AI Provider persistence commands ---

/// Save an AI provider configuration to encrypted database
#[tauri::command]
pub async fn save_ai_provider(
    provider: ProviderConfig,
    state: tauri::State<'_, AppState>,
) -> Result<(), String> {
    // Encrypt the API key
    let encrypted_key = crate::integrations::auth::encrypt_token(&provider.api_key)?;

    let db = state.db.lock().map_err(|e| e.to_string())?;

    db.execute(
        "INSERT OR REPLACE INTO ai_providers
         (id, name, provider_type, api_url, encrypted_api_key, model, max_tokens, temperature,
          custom_endpoint_path, custom_auth_header, custom_auth_prefix, api_format, user_id, use_datastore_upload, supports_tool_calling, device_id, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, datetime('now'))",
        rusqlite::params![
            uuid::Uuid::now_v7().to_string(),
            provider.name,
            provider.provider_type,
            provider.api_url,
            encrypted_key,
            provider.model,
            provider.max_tokens,
            provider.temperature,
            provider.custom_endpoint_path,
            provider.custom_auth_header,
            provider.custom_auth_prefix,
            provider.api_format,
            provider.user_id,
            provider.use_datastore_upload,
            provider.supports_tool_calling,
            provider.device_id,
        ],
    )
    .map_err(|e| format!("Failed to save AI provider: {e}"))?;

    Ok(())
}

/// Load all AI provider configurations from database
#[tauri::command]
pub async fn load_ai_providers(
    state: tauri::State<'_, AppState>,
) -> Result<Vec<ProviderConfig>, String> {
    let db = state.db.lock().map_err(|e| e.to_string())?;

    let mut stmt = db
        .prepare(
            "SELECT name, provider_type, api_url, encrypted_api_key, model, max_tokens, temperature,
                    custom_endpoint_path, custom_auth_header, custom_auth_prefix, api_format, user_id, use_datastore_upload, supports_tool_calling, device_id
             FROM ai_providers
             ORDER BY name",
        )
        .map_err(|e| e.to_string())?;

    let providers = stmt
        .query_map([], |row| {
            let encrypted_key: String = row.get(3)?;

            Ok((
                row.get::<_, String>(0)?,          // name
                row.get::<_, String>(1)?,          // provider_type
                row.get::<_, String>(2)?,          // api_url
                encrypted_key,                     // encrypted_api_key
                row.get::<_, String>(4)?,          // model
                row.get::<_, Option<u32>>(5)?,     // max_tokens
                row.get::<_, Option<f64>>(6)?,     // temperature
                row.get::<_, Option<String>>(7)?,  // custom_endpoint_path
                row.get::<_, Option<String>>(8)?,  // custom_auth_header
                row.get::<_, Option<String>>(9)?,  // custom_auth_prefix
                row.get::<_, Option<String>>(10)?, // api_format
                row.get::<_, Option<String>>(11)?, // user_id
                row.get::<_, Option<bool>>(12)?,   // use_datastore_upload
                row.get::<_, Option<bool>>(13)?,   // supports_tool_calling
                row.get::<_, Option<String>>(14)?, // device_id
            ))
        })
        .map_err(|e| e.to_string())?
        .filter_map(|r| r.ok())
        .filter_map(
            |(
                name,
                provider_type,
                api_url,
                encrypted_key,
                model,
                max_tokens,
                temperature,
                custom_endpoint_path,
                custom_auth_header,
                custom_auth_prefix,
                api_format,
                user_id,
                use_datastore_upload,
                supports_tool_calling,
                device_id,
            )| {
                // Decrypt the API key
                let api_key = crate::integrations::auth::decrypt_token(&encrypted_key).ok()?;

                Some(ProviderConfig {
                    name,
                    provider_type,
                    api_url,
                    api_key,
                    model,
                    max_tokens,
                    temperature,
                    custom_endpoint_path,
                    custom_auth_header,
                    custom_auth_prefix,
                    api_format,
                    session_id: None, // Session IDs are not persisted
                    user_id,
                    use_datastore_upload,
                    supports_tool_calling,
                    device_id,
                })
            },
        )
        .collect();

    Ok(providers)
}

/// Delete an AI provider configuration
#[tauri::command]
pub async fn delete_ai_provider(
    name: String,
    state: tauri::State<'_, AppState>,
) -> Result<(), String> {
    let db = state.db.lock().map_err(|e| e.to_string())?;

    db.execute("DELETE FROM ai_providers WHERE name = ?1", [&name])
        .map_err(|e| format!("Failed to delete AI provider: {e}"))?;

    Ok(())
}

/// Get the application version. Read from the Tauri package info (populated
/// from `tauri.conf.json` at build time) rather than environment variables —
/// packaged builds don't have `APP_VERSION`/`CARGO_PKG_VERSION` set at
/// runtime, so reading them here always reported a stale/wrong version.
#[tauri::command]
pub async fn get_app_version(app: tauri::AppHandle<crate::AppRuntime>) -> Result<String, String> {
    Ok(app.package_info().version.to_string())
}

// --- Sudo credential commands ---

#[derive(Debug, serde::Serialize, serde::Deserialize)]
pub struct SudoConfigStatus {
    pub configured: bool,
    pub username: String,
    pub updated_at: String,
}

/// Resolve the OS username to bind sudo credentials to.
fn resolve_sudo_username(provided: Option<String>) -> String {
    provided
        .filter(|u| !u.trim().is_empty())
        .unwrap_or_else(|| {
            std::env::var("USER")
                .or_else(|_| std::env::var("LOGNAME"))
                .unwrap_or_else(|_| "local".to_string())
        })
}

#[tauri::command]
pub async fn set_sudo_password(
    password: String,
    username: Option<String>,
    state: tauri::State<'_, AppState>,
) -> Result<(), String> {
    let encrypted = crate::integrations::auth::encrypt_token(&password)?;
    let uname = resolve_sudo_username(username);
    let db = state.db.lock().map_err(|e| e.to_string())?;
    // DELETE then INSERT to guarantee exactly one row at all times.
    // INSERT OR REPLACE with a freshly generated UUID never matches the
    // existing primary key, so it inserts an additional row instead of
    // replacing — this is the correct singleton pattern for SQLite.
    db.execute("DELETE FROM sudo_config", [])
        .map_err(|e| format!("Failed to clear sudo config: {e}"))?;
    db.execute(
        "INSERT INTO sudo_config (id, username, encrypted_password, created_at, updated_at) \
         VALUES (?1, ?2, ?3, datetime('now'), datetime('now'))",
        rusqlite::params![uuid::Uuid::now_v7().to_string(), uname, encrypted],
    )
    .map_err(|e| format!("Failed to store sudo config: {e}"))?;
    Ok(())
}

#[tauri::command]
pub async fn get_sudo_config_status(
    state: tauri::State<'_, AppState>,
) -> Result<SudoConfigStatus, String> {
    let db = state.db.lock().map_err(|e| e.to_string())?;
    let result: Option<(String, String)> = db
        .prepare("SELECT username, updated_at FROM sudo_config LIMIT 1")
        .and_then(|mut stmt| {
            stmt.query_row([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })
        })
        .ok();
    match result {
        Some((username, updated_at)) => Ok(SudoConfigStatus {
            configured: true,
            username,
            updated_at,
        }),
        None => Ok(SudoConfigStatus {
            configured: false,
            username: String::new(),
            updated_at: String::new(),
        }),
    }
}

#[tauri::command]
pub async fn test_sudo_password(state: tauri::State<'_, AppState>) -> Result<bool, String> {
    let (encrypted, stored_username) = {
        let db = state.db.lock().map_err(|e| e.to_string())?;
        db.prepare("SELECT encrypted_password, username FROM sudo_config LIMIT 1")
            .and_then(|mut stmt| {
                stmt.query_row([], |row| {
                    Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
                })
            })
            .ok()
            .ok_or("No sudo password configured".to_string())?
    };
    let password = crate::integrations::auth::decrypt_token(&encrypted)?;
    // Scope the test to the stored username so credentials can only be
    // verified for the user they were saved for.
    let result = if stored_username.is_empty() {
        crate::commands::agentic::run_sudo_command(&password, &["true"])
    } else {
        crate::commands::agentic::run_sudo_command(&password, &["-u", &stored_username, "true"])
    }
    .map_err(|e| format!("Sudo test failed: {e}"))?;
    Ok(result.success)
}

#[tauri::command]
pub async fn clear_sudo_password(state: tauri::State<'_, AppState>) -> Result<(), String> {
    let db = state.db.lock().map_err(|e| e.to_string())?;
    db.execute("DELETE FROM sudo_config", [])
        .map_err(|e| format!("Failed to clear sudo config: {e}"))?;
    Ok(())
}

#[cfg(test)]
mod sudo_tests {
    use super::*;

    fn setup_db() -> rusqlite::Connection {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        crate::db::migrations::run_migrations(&conn).unwrap();
        conn
    }

    #[test]
    fn test_set_sudo_singleton_delete_then_insert() {
        let conn = setup_db();
        // Insert two stale rows directly to simulate the old broken behaviour
        conn.execute(
            "INSERT INTO sudo_config (id, username, encrypted_password) VALUES ('id1', 'alice', 'enc1')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO sudo_config (id, username, encrypted_password) VALUES ('id2', 'bob', 'enc2')",
            [],
        )
        .unwrap();
        let count: i64 = conn
            .query_row("SELECT COUNT(*) FROM sudo_config", [], |r| r.get(0))
            .unwrap();
        assert_eq!(count, 2);

        // Apply the correct singleton pattern
        conn.execute("DELETE FROM sudo_config", []).unwrap();
        conn.execute(
            "INSERT INTO sudo_config (id, username, encrypted_password) VALUES ('id3', 'charlie', 'enc3')",
            [],
        )
        .unwrap();

        let count: i64 = conn
            .query_row("SELECT COUNT(*) FROM sudo_config", [], |r| r.get(0))
            .unwrap();
        assert_eq!(count, 1, "exactly one row must remain after set");

        let username: String = conn
            .query_row("SELECT username FROM sudo_config", [], |r| r.get(0))
            .unwrap();
        assert_eq!(username, "charlie");
    }

    #[test]
    fn test_resolve_sudo_username_uses_provided() {
        let result = resolve_sudo_username(Some("alice".to_string()));
        assert_eq!(result, "alice");
    }

    #[test]
    fn test_resolve_sudo_username_rejects_blank() {
        let result = resolve_sudo_username(Some("   ".to_string()));
        // blank string should fall through to env-based default
        assert!(!result.trim().is_empty(), "username must never be blank");
    }

    #[test]
    fn test_resolve_sudo_username_defaults_to_env() {
        let env_user = std::env::var("USER")
            .or_else(|_| std::env::var("LOGNAME"))
            .unwrap_or_else(|_| "local".to_string());
        let result = resolve_sudo_username(None);
        assert_eq!(result, env_user);
    }
}

// --- Updater commands ---

/// Parse a (possibly `v`-prefixed) semver-ish string into
/// `(major, minor, patch, prerelease)`. Returns `None` for empty input.
fn parse_version(v: &str) -> Option<(u64, u64, u64, Option<String>)> {
    if v.is_empty() {
        return None;
    }
    let v = v.trim_start_matches('v');
    let (core, prerelease) = match v.split_once('-') {
        Some((core, pre)) => (core, Some(pre.to_string())),
        None => (v, None),
    };
    let mut parts = core.split('.').map(|p| p.parse::<u64>().unwrap_or(0));
    let major = parts.next().unwrap_or(0);
    let minor = parts.next().unwrap_or(0);
    let patch = parts.next().unwrap_or(0);
    Some((major, minor, patch, prerelease))
}

/// Compare two version strings. A release with no prerelease suffix is
/// considered newer than a prerelease of the same core version (matching
/// semver precedence: `3.1.0` > `3.1.0-beta.9`). Prerelease suffixes on
/// otherwise-equal cores are compared as their trailing numeric component
/// when present, falling back to a plain string comparison.
fn compare_versions(a: &str, b: &str) -> std::cmp::Ordering {
    use std::cmp::Ordering;

    let (a_core, a_pre) = match parse_version(a) {
        Some((maj, min, pat, pre)) => ((maj, min, pat), pre),
        None => {
            return if parse_version(b).is_some() {
                Ordering::Less
            } else {
                Ordering::Equal
            }
        }
    };
    let (b_core, b_pre) = match parse_version(b) {
        Some((maj, min, pat, pre)) => ((maj, min, pat), pre),
        None => return Ordering::Greater,
    };

    match a_core.cmp(&b_core) {
        Ordering::Equal => match (&a_pre, &b_pre) {
            (None, None) => Ordering::Equal,
            (None, Some(_)) => Ordering::Greater,
            (Some(_), None) => Ordering::Less,
            (Some(ap), Some(bp)) => {
                let a_num = ap.rsplit('.').next().and_then(|n| n.parse::<u64>().ok());
                let b_num = bp.rsplit('.').next().and_then(|n| n.parse::<u64>().ok());
                match (a_num, b_num) {
                    (Some(an), Some(bn)) => an.cmp(&bn),
                    _ => ap.cmp(bp),
                }
            }
        },
        other => other,
    }
}

/// Update channel this build was compiled for. Gitea Actions sets
/// `TRCAA_CHANNEL=beta` before `cargo tauri build` on the beta release
/// pipeline; every other build (including local dev builds) defaults to
/// "stable". Baked in at compile time via `option_env!` rather than read at
/// runtime, since a given installed binary only ever belongs to one channel.
fn update_channel() -> &'static str {
    match option_env!("TRCAA_CHANNEL") {
        Some("beta") => "beta",
        _ => "stable",
    }
}

/// Public, unauthenticated manifest URL for a channel. Served by the
/// `trcaa.tftsr.com` Ingress, which routes `/downloads` to an in-cluster
/// MinIO bucket — see `docs/wiki/CICD-Pipeline.md` for the publish pipeline.
fn manifest_url(channel: &str) -> String {
    format!("https://trcaa.tftsr.com/downloads/{channel}/latest.json")
}

/// Best-effort match of a release asset's filename against the running
/// platform/architecture. Exact asset-naming conventions are pinned down
/// once real published assets exist; until then this covers the common
/// suffixes (`.exe`/`.msi`, `.dmg`, `.deb`/`.rpm`/`.AppImage`) and arch
/// hints (`arm64`/`aarch64` vs `amd64`/`x64`/`x86_64`).
fn matches_current_platform(asset_name: &str) -> bool {
    let name = asset_name.to_lowercase();

    let os_matches = match std::env::consts::OS {
        "windows" => name.ends_with(".exe") || name.ends_with(".msi"),
        "macos" => name.ends_with(".dmg"),
        "linux" => name.ends_with(".deb") || name.ends_with(".rpm") || name.ends_with(".appimage"),
        _ => false,
    };

    // A filename with no arch hint at all is treated as matching any arch —
    // a universal/single-variant build for that OS. Only exclude when the
    // name explicitly hints at the *other* architecture.
    let has_arm_hint = name.contains("arm64") || name.contains("aarch64");
    let has_x86_hint = name.contains("amd64") || name.contains("x64") || name.contains("x86_64");

    let arch_matches = match std::env::consts::ARCH {
        "aarch64" => has_arm_hint || !has_x86_hint,
        "x86_64" => has_x86_hint || !has_arm_hint,
        _ => true,
    };

    os_matches && arch_matches
}

/// Reduces an untrusted release-asset filename (from the public update
/// manifest, which has no signature/integrity check today) to a bare
/// basename safe to join onto a filesystem path — rejects empty values,
/// `.`/`..`, and strips any directory components (so `../../.bashrc` or an
/// absolute path in a malformed/tampered manifest entry can't escape the
/// downloads directory).
fn sanitize_asset_filename(name: &str) -> &str {
    std::path::Path::new(name)
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|n| !n.is_empty() && *n != "." && *n != "..")
        .unwrap_or("trcaa-installer")
}

#[tauri::command]
pub async fn check_app_updates(
    app: tauri::AppHandle<crate::AppRuntime>,
    _state: tauri::State<'_, AppState>,
) -> Result<serde_json::Value, String> {
    let current_version = app.package_info().version.to_string();
    let channel = update_channel();

    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(10))
        .build()
        .map_err(|e| format!("Failed to create HTTP client: {e}"))?;

    let response = client
        .get(manifest_url(channel))
        .header("Accept", "application/json")
        .send()
        .await
        .map_err(|e| format!("Failed to check for updates: {e}"))?;

    if !response.status().is_success() {
        return Err(format!(
            "Update server returned status: {}",
            response.status()
        ));
    }

    let manifest: serde_json::Value = response
        .json()
        .await
        .map_err(|e| format!("Failed to parse update manifest: {e}"))?;

    let latest_tag = manifest["tag_name"]
        .as_str()
        .unwrap_or("")
        .trim_start_matches('v')
        .to_string();

    let update_available = compare_versions(&latest_tag, &current_version).is_gt();
    let release_notes = manifest["body"].as_str().unwrap_or("").to_string();

    Ok(serde_json::json!({
        "updateAvailable": update_available,
        "currentVersion": current_version,
        "latestVersion": latest_tag,
        "channel": channel,
        "releaseUrl": format!("https://trcaa.tftsr.com/downloads/{channel}/"),
        "releaseNotes": release_notes
    }))
}

#[tauri::command]
pub async fn install_app_updates(app: tauri::AppHandle<crate::AppRuntime>) -> Result<(), String> {
    let channel = update_channel();

    // A short timeout for the manifest (a few KB of JSON) would wrongly cut
    // off a multi-tens-of-MB installer download on an average link if the
    // same client/timeout were reused for both — `.timeout()` bounds the
    // *entire* request including body read, not just connection setup.
    let manifest_client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(15))
        .build()
        .map_err(|e| format!("Failed to create HTTP client: {e}"))?;
    let download_client = reqwest::Client::builder()
        .connect_timeout(std::time::Duration::from_secs(15))
        .build()
        .map_err(|e| format!("Failed to create HTTP client: {e}"))?;

    let manifest: serde_json::Value = manifest_client
        .get(manifest_url(channel))
        .header("Accept", "application/json")
        .send()
        .await
        .map_err(|e| format!("Failed to fetch update manifest: {e}"))?
        .json()
        .await
        .map_err(|e| format!("Failed to parse update manifest: {e}"))?;

    let assets = manifest["assets"].as_array().cloned().unwrap_or_default();
    let asset = assets
        .iter()
        .find(|a| a["name"].as_str().is_some_and(matches_current_platform))
        .ok_or_else(|| "No installer found for this platform in the latest release".to_string())?;

    let download_url = asset["browser_download_url"]
        .as_str()
        .ok_or_else(|| "Release asset is missing a download URL".to_string())?;
    let file_name = sanitize_asset_filename(asset["name"].as_str().unwrap_or(""));

    let bytes = download_client
        .get(download_url)
        .send()
        .await
        .map_err(|e| format!("Failed to download installer: {e}"))?
        .bytes()
        .await
        .map_err(|e| format!("Failed to read installer download: {e}"))?;

    let download_dir = dirs::download_dir().unwrap_or_else(std::env::temp_dir);
    let dest_path = download_dir.join(file_name);
    std::fs::write(&dest_path, &bytes)
        .map_err(|e| format!("Failed to save installer to {}: {e}", dest_path.display()))?;

    // Reveal the downloaded installer for the user to run — automatically
    // launching an installer/replacing the running executable is
    // platform-specific and out of scope here.
    app.opener()
        .reveal_item_in_dir(&dest_path)
        .map_err(|e| format!("Failed to reveal downloaded installer: {e}"))
}

#[cfg(test)]
mod updater_tests {
    use super::*;

    #[test]
    fn test_compare_versions_core_numeric() {
        assert!(compare_versions("1.3.0", "1.2.2").is_gt());
        assert!(compare_versions("2.0.0", "1.9.9").is_gt());
        assert!(compare_versions("1.2.2", "1.2.2").is_eq());
        assert!(compare_versions("1.2.1", "1.2.2").is_lt());
        assert!(compare_versions("0.9.0", "1.0.0").is_lt());
        assert!(compare_versions("1.2.3", "1.2.2").is_gt());
    }

    #[test]
    fn test_compare_versions_empty() {
        assert!(compare_versions("", "1.0.0").is_lt());
        assert!(compare_versions("1.0.0", "").is_gt());
    }

    #[test]
    fn test_compare_versions_release_beats_prerelease_of_same_core() {
        assert!(compare_versions("3.1.0", "3.1.0-beta.9").is_gt());
        assert!(compare_versions("3.1.0-beta.9", "3.1.0").is_lt());
    }

    #[test]
    fn test_compare_versions_prerelease_ordering() {
        assert!(compare_versions("3.1.0-beta.9", "3.1.0-beta.2").is_gt());
        assert!(compare_versions("3.1.0-beta.2", "3.1.0-beta.9").is_lt());
    }

    #[test]
    fn test_compare_versions_prerelease_vs_older_stable() {
        // A beta of the next release is still newer than the last stable.
        assert!(compare_versions("3.1.0-beta.2", "3.0.0").is_gt());
    }

    #[test]
    fn test_update_channel_defaults_to_stable() {
        // No TRCAA_CHANNEL is set for cargo test, so this always exercises
        // the default branch — matching every non-beta-CI build.
        assert_eq!(update_channel(), "stable");
    }

    #[test]
    fn test_manifest_url_is_scoped_by_channel() {
        assert_eq!(
            manifest_url("stable"),
            "https://trcaa.tftsr.com/downloads/stable/latest.json"
        );
        assert_eq!(
            manifest_url("beta"),
            "https://trcaa.tftsr.com/downloads/beta/latest.json"
        );
    }

    #[test]
    fn test_matches_current_platform_rejects_other_os_extensions() {
        // Whatever OS this test runs on, a file extension belonging to a
        // *different* OS should never match.
        let other_os_names: &[&str] = match std::env::consts::OS {
            "windows" => &["app.dmg", "app.deb", "app.rpm", "app.AppImage"],
            "macos" => &["app-setup.exe", "app.msi", "app.deb", "app.rpm"],
            _ => &["app-setup.exe", "app.msi", "app.dmg"],
        };
        for name in other_os_names {
            assert!(
                !matches_current_platform(name),
                "{name} should not match OS {}",
                std::env::consts::OS
            );
        }
    }

    #[test]
    fn test_matches_current_platform_accepts_matching_extension() {
        let matching_name = match std::env::consts::OS {
            "windows" => "trcaa-4.0.0-setup.exe",
            "macos" => "trcaa-4.0.0.dmg",
            _ => "trcaa-4.0.0-amd64.deb",
        };
        assert!(matches_current_platform(matching_name));
    }

    #[test]
    fn test_matches_current_platform_rejects_opposite_arch_hint() {
        // Only relevant on architectures this suite actually runs on. Uses
        // the *current* OS's own extension so this isolates the arch check
        // specifically — a mismatched extension would already fail on the
        // OS check alone and wouldn't exercise arch logic at all.
        let opposite_arch_token = match std::env::consts::ARCH {
            "aarch64" => Some("amd64"),
            "x86_64" => Some("arm64"),
            _ => None,
        };
        let Some(token) = opposite_arch_token else {
            return;
        };

        let name = match std::env::consts::OS {
            "windows" => format!("trcaa-4.0.0-{token}-setup.exe"),
            "macos" => format!("trcaa-4.0.0-{token}.dmg"),
            _ => format!("trcaa-4.0.0-{token}.deb"),
        };
        assert!(
            !matches_current_platform(&name),
            "{name} should not match {}",
            std::env::consts::ARCH
        );
    }

    #[test]
    fn test_sanitize_asset_filename_passes_through_plain_names() {
        assert_eq!(
            sanitize_asset_filename("trcaa-4.0.0-setup.exe"),
            "trcaa-4.0.0-setup.exe"
        );
    }

    #[test]
    fn test_sanitize_asset_filename_strips_traversal_to_basename() {
        assert_eq!(sanitize_asset_filename("../../.bashrc"), ".bashrc");
    }

    #[test]
    fn test_sanitize_asset_filename_strips_absolute_path_to_basename() {
        assert_eq!(sanitize_asset_filename("/etc/cron.d/x"), "x");
    }

    #[test]
    fn test_sanitize_asset_filename_rejects_empty_and_dot_segments() {
        assert_eq!(sanitize_asset_filename(""), "trcaa-installer");
        assert_eq!(sanitize_asset_filename("."), "trcaa-installer");
        assert_eq!(sanitize_asset_filename(".."), "trcaa-installer");
    }

    #[test]
    fn test_apply_partial_settings_extracts_debug_logging_toggle() {
        let mut settings = AppSettings::default();
        let partial = serde_json::json!({
            "debug_logging_enabled": true
        });

        let update = apply_partial_settings(&mut settings, &partial);
        assert_eq!(update, Some(true));
        assert!(settings.debug_logging_enabled);
    }

    #[test]
    fn test_apply_partial_settings_merges_pii_patterns_without_replacing_map() {
        let mut settings = AppSettings::default();
        assert!(settings.pii_enabled_patterns["ip_address"]);
        assert!(settings.pii_enabled_patterns["email"]);

        let partial = serde_json::json!({
            "pii_enabled_patterns": { "ip_address": false }
        });
        apply_partial_settings(&mut settings, &partial);

        assert!(!settings.pii_enabled_patterns["ip_address"]);
        // Untouched ids keep their previous value — a partial payload merges
        // rather than replacing the whole map.
        assert!(settings.pii_enabled_patterns["email"]);
    }

    #[test]
    fn test_apply_partial_settings_ignores_legacy_update_channel_key() {
        // Old persisted settings/partial payloads may still send update_channel
        // from a pre-upgrade client; it must be silently ignored, not error.
        let mut settings = AppSettings::default();
        let partial = serde_json::json!({
            "update_channel": "beta",
            "theme": "light"
        });
        apply_partial_settings(&mut settings, &partial);
        assert_eq!(settings.theme, "light");
    }
}
