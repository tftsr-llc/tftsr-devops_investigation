// Copyright (c) 2025 Shaun Arman
// MIT License - see LICENSE file for details

//! Tauri IPC handlers for the global SSH jump/bastion server (Feature:
//! "Global Jump Server"). Thin wrappers around
//! [`crate::remote::jump_server`]'s DB-backed load/save plus a live
//! connectivity test, mirroring the shape of the existing SSH tunnel
//! commands in `commands/database.rs` (`establish_db_ssh_tunnel`,
//! `verify_db_ssh_tunnel`).
//!
//! Secrets never leave the backend except when explicitly requested by the
//! settings UI to show "is a secret configured" state -- `load` returns
//! `has_password`/`has_private_key_data`/`has_key_passphrase` booleans
//! instead of the actual secret values, so the frontend never has a
//! plaintext secret to accidentally persist to `localStorage`.

use tauri::State;

use crate::remote::jump_server::{self, JumpServerConfig, JumpServerSaveInput};
use crate::state::AppState;

/// Redacted view of the jump server config returned to the frontend.
/// Never contains secret values -- only booleans indicating whether a
/// secret is currently stored, so a settings UI can render "configured" /
/// "not configured" without ever holding the plaintext secret in JS state
/// (and therefore never risking a localStorage round-trip of it).
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct JumpServerConfigView {
    pub enabled: bool,
    pub hostname: String,
    pub port: u16,
    pub username: String,
    pub has_password: bool,
    pub private_key_path: Option<String>,
    pub has_private_key_data: bool,
    pub has_key_passphrase: bool,
}

impl From<&JumpServerConfig> for JumpServerConfigView {
    fn from(cfg: &JumpServerConfig) -> Self {
        JumpServerConfigView {
            enabled: cfg.enabled,
            hostname: cfg.hostname.clone(),
            port: cfg.port,
            username: cfg.username.clone(),
            has_password: cfg.password.is_some(),
            private_key_path: cfg.private_key_path.clone(),
            has_private_key_data: cfg.private_key_data.is_some(),
            has_key_passphrase: cfg.key_passphrase.is_some(),
        }
    }
}

/// Load the current global jump server config (redacted -- no secret
/// values). Returns `None` if never configured.
///
/// Intentionally has no `licensing::guard::require` entitlement check,
/// unlike neighboring DB-GUI/remote-desktop command handlers: the global
/// jump server is a free, app-wide setting available to every user per the
/// original feature description, not a licensed feature. This is a
/// deliberate omission, not an oversight -- see the same note on
/// [`save_jump_server_config`] and [`test_jump_server_connection`].
#[tauri::command]
pub fn load_jump_server_config(
    state: State<'_, AppState>,
) -> Result<Option<JumpServerConfigView>, String> {
    let db = state
        .db
        .lock()
        .map_err(|e| format!("Failed to lock database: {e}"))?;
    let cfg =
        jump_server::load(&db).map_err(|e| format!("Failed to load jump server config: {e}"))?;
    Ok(cfg.as_ref().map(JumpServerConfigView::from))
}

/// Save the global jump server config. Secret fields (`password`,
/// `private_key_data`, `key_passphrase`) use "unchanged unless specified"
/// sentinel semantics -- see [`crate::remote::jump_server::merge_secrets`].
///
/// Rejects the save with an error when `enabled: true` is requested but
/// the merged config isn't actually usable (empty hostname/username) --
/// otherwise the DB/RDP/VNC SSH tunnel opt-in paths would silently treat
/// this as "not configured" (per `should_use_jump_server`) while the UI
/// shows the toggle as on, which is confusing and easy to miss.
///
/// Intentionally has no `licensing::guard::require` entitlement check --
/// see [`load_jump_server_config`]'s doc comment for why.
#[tauri::command]
pub fn save_jump_server_config(
    state: State<'_, AppState>,
    input: JumpServerSaveInput,
) -> Result<(), String> {
    let db = state
        .db
        .lock()
        .map_err(|e| format!("Failed to lock database: {e}"))?;
    let existing =
        jump_server::load(&db).map_err(|e| format!("Failed to load jump server config: {e}"))?;
    let merged = jump_server::merge_secrets(existing.as_ref(), input);
    if merged.enabled && !merged.is_configured() {
        return Err(
            "Jump server cannot be enabled without both a hostname and a username".to_string(),
        );
    }
    jump_server::save(&db, &merged)
        .map_err(|e| format!("Failed to save jump server config: {e}"))?;

    crate::audit::log::write_audit_event(
        &db,
        "jump_server_config_saved",
        "jump_server",
        "global",
        &serde_json::json!({
            "enabled": merged.enabled,
            "hostname": merged.hostname,
            "port": merged.port,
        })
        .to_string(),
    )
    .map_err(|e| format!("Failed to write audit log: {e}"))?;

    Ok(())
}

/// Test connectivity to the currently-saved global jump server (does not
/// persist anything). Returns `Ok(message)` on success, `Err(message)` on
/// failure -- both are safe to display verbatim, they only ever describe
/// hostname/port/auth-method-level failures, never secret values.
///
/// Intentionally has no `licensing::guard::require` entitlement check --
/// see [`load_jump_server_config`]'s doc comment for why.
#[tauri::command]
pub async fn test_jump_server_connection(state: State<'_, AppState>) -> Result<String, String> {
    let cfg = {
        let db = state
            .db
            .lock()
            .map_err(|e| format!("Failed to lock database: {e}"))?;
        jump_server::load(&db).map_err(|e| format!("Failed to load jump server config: {e}"))?
    };
    let cfg = cfg.ok_or_else(|| "No jump server configured".to_string())?;
    if !cfg.is_configured() {
        return Err("Jump server is missing hostname or username".to_string());
    }

    let tunnel_config = cfg.to_ssh_tunnel_config();
    let mut tunnel = crate::remote::ssh_tunnel::SshTunnel::new(tunnel_config);
    match tunnel.connect().await {
        Ok(()) => {
            let _ = tunnel.disconnect().await;
            Ok(format!(
                "Connected successfully to {}:{}",
                cfg.hostname, cfg.port
            ))
        }
        Err(e) => Err(format!("Connection failed: {e}")),
    }
}

#[cfg(test)]
mod save_validation_tests {
    use super::*;
    use crate::remote::jump_server::merge_secrets;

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

    /// SUGGESTION F regression test: `save_jump_server_config` should
    /// reject an `enabled: true` save when the merged config isn't
    /// actually usable (empty hostname or username), mirroring the guard
    /// added to the command handler (`merged.enabled &&
    /// !merged.is_configured()`).
    #[test]
    fn enabled_with_empty_hostname_is_rejected() {
        let incoming = save_input(|i| i.hostname = String::new());
        let merged = merge_secrets(None, incoming);
        assert!(merged.enabled && !merged.is_configured());
    }

    #[test]
    fn enabled_with_empty_username_is_rejected() {
        let incoming = save_input(|i| i.username = String::new());
        let merged = merge_secrets(None, incoming);
        assert!(merged.enabled && !merged.is_configured());
    }

    #[test]
    fn enabled_with_hostname_and_username_is_accepted() {
        let incoming = save_input(|_| {});
        let merged = merge_secrets(None, incoming);
        assert!(merged.enabled && merged.is_configured());
    }

    #[test]
    fn disabled_with_empty_hostname_is_still_accepted() {
        // Disabling doesn't require a usable config -- only an *enabled*
        // save is gated.
        let incoming = save_input(|i| {
            i.enabled = false;
            i.hostname = String::new();
        });
        let merged = merge_secrets(None, incoming);
        assert!(!merged.enabled);
    }
}
