// Shell Command Execution Tauri Commands
//
// This module provides Tauri commands for the frontend to:
// - Manage kubeconfig files (upload, list, activate, delete)
// - Respond to shell command approval requests
// - List command execution history
// - Check kubectl installation status

use crate::shell::kubeconfig_sync::{SyncSettings, SyncSummary};
use crate::shell::KubeconfigInfo;
use crate::state::{AppState, ApprovalResponse};
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use tauri::State;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CommandExecution {
    pub id: String,
    pub command: String,
    pub tier: i32,
    pub approval_status: String,
    pub exit_code: Option<i32>,
    pub stdout: Option<String>,
    pub stderr: Option<String>,
    pub execution_time_ms: Option<i64>,
    pub executed_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KubectlStatus {
    pub installed: bool,
    pub path: Option<String>,
    pub version: Option<String>,
}

#[tauri::command]
pub async fn upload_kubeconfig(
    name: String,
    content: String,
    state: State<'_, AppState>,
) -> Result<String, String> {
    crate::licensing::guard::require(&state, crate::licensing::guard::Entitlement::Kubernetes)?;
    // Generate ID
    let id = uuid::Uuid::now_v7().to_string();

    // Parse kubeconfig to extract context.
    // Use current-context to select the right entry — the user's kubeconfig may
    // have multiple contexts and current-context is the one kubectl defaults to.
    let contexts = crate::shell::kubeconfig::parse_kubeconfig_contexts(&content)?;

    let current_context_name = crate::shell::kubeconfig::extract_current_context_name(&content);

    let context = if let Some(ref current) = current_context_name {
        contexts
            .iter()
            .find(|c| &c.name == current)
            .or_else(|| contexts.first())
            .ok_or_else(|| "No contexts found in kubeconfig".to_string())?
    } else {
        contexts
            .first()
            .ok_or_else(|| "No contexts found in kubeconfig".to_string())?
    };

    // Encrypt content
    let encrypted_content = crate::integrations::auth::encrypt_token(&content)?;

    // Store in database
    {
        let db = state.db.lock().map_err(|e| e.to_string())?;
        db.execute(
            "INSERT INTO kubeconfig_files (id, name, encrypted_content, context, cluster_url, is_active)
             VALUES (?1, ?2, ?3, ?4, ?5, 0)",
            params![&id, &name, &encrypted_content, &context.name, &context.cluster_url],
        ).map_err(|e| format!("Failed to store kubeconfig: {e}"))?;
    }

    Ok(id)
}

#[tauri::command]
pub fn list_kubeconfigs(state: State<'_, AppState>) -> Result<Vec<KubeconfigInfo>, String> {
    crate::licensing::guard::require(&state, crate::licensing::guard::Entitlement::Kubernetes)?;
    let db = state.db.lock().map_err(|e| e.to_string())?;

    let mut stmt = db
        .prepare("SELECT id, name, context, cluster_url, is_active, source_path FROM kubeconfig_files ORDER BY uploaded_at DESC")
        .map_err(|e| format!("Failed to prepare statement: {e}"))?;

    let configs = stmt
        .query_map([], |row| {
            Ok(KubeconfigInfo {
                id: row.get(0)?,
                name: row.get(1)?,
                context: row.get(2)?,
                cluster_url: row.get(3)?,
                is_active: row.get::<_, i32>(4)? != 0,
                source_path: row.get(5)?,
            })
        })
        .map_err(|e| format!("Failed to query kubeconfigs: {e}"))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| format!("Failed to collect results: {e}"))?;

    Ok(configs)
}

#[tauri::command]
pub fn activate_kubeconfig(id: String, state: State<'_, AppState>) -> Result<(), String> {
    crate::licensing::guard::require(&state, crate::licensing::guard::Entitlement::Kubernetes)?;
    let db = state.db.lock().map_err(|e| e.to_string())?;

    crate::shell::kubeconfig_sync::activate(&db, &id)
}

#[tauri::command]
pub async fn delete_kubeconfig(id: String, state: State<'_, AppState>) -> Result<(), String> {
    crate::licensing::guard::require(&state, crate::licensing::guard::Entitlement::Kubernetes)?;
    {
        let db = state.db.lock().map_err(|e| e.to_string())?;
        crate::shell::kubeconfig_sync::delete_entry(&db, &id)?;
    }
    state.clusters.lock().await.remove(&id);

    Ok(())
}

#[tauri::command]
pub fn get_kubeconfig_sync_settings(state: State<'_, AppState>) -> Result<SyncSettings, String> {
    crate::licensing::guard::require(&state, crate::licensing::guard::Entitlement::Kubernetes)?;
    let db = state.db.lock().map_err(|e| e.to_string())?;
    crate::shell::kubeconfig_sync::load_settings(&db)
}

#[tauri::command]
pub async fn set_kubeconfig_watch_dir(
    app: tauri::AppHandle<crate::AppRuntime>,
    dir: Option<String>,
    state: State<'_, AppState>,
) -> Result<(), String> {
    crate::licensing::guard::require(&state, crate::licensing::guard::Entitlement::Kubernetes)?;
    let dir = crate::shell::kubeconfig_sync::validate_watch_dir(dir.as_deref())?;
    {
        let db = state.db.lock().map_err(|e| e.to_string())?;
        crate::shell::kubeconfig_sync::change_watch_dir(&db, dir.as_deref())?;
    }
    crate::shell::kubeconfig_sync::run_sync(&app, &state).await?;
    Ok(())
}

#[tauri::command]
pub fn set_kubeconfig_verify_certificates(
    enabled: bool,
    state: State<'_, AppState>,
) -> Result<(), String> {
    crate::licensing::guard::require(&state, crate::licensing::guard::Entitlement::Kubernetes)?;
    let db = state.db.lock().map_err(|e| e.to_string())?;
    crate::shell::kubeconfig_sync::change_verify_certificates(&db, enabled)?;
    // Only once it is stored and audited.
    crate::shell::kubeconfig::set_verify_certificates(enabled);
    Ok(())
}

#[tauri::command]
pub async fn sync_kubeconfigs(
    app: tauri::AppHandle<crate::AppRuntime>,
    state: State<'_, AppState>,
) -> Result<SyncSummary, String> {
    crate::licensing::guard::require(&state, crate::licensing::guard::Entitlement::Kubernetes)?;
    crate::shell::kubeconfig_sync::run_sync(&app, &state).await
}

/// Licenses of which one is needed to give this answer. Remembering a command
/// creates a shell rule, which only Kubernetes can see or remove.
pub(crate) fn approval_licenses(decision: &str) -> &'static [crate::licensing::guard::Entitlement] {
    use crate::licensing::guard::Entitlement::*;
    match decision {
        "deny" => &[],
        "allow_once" => &[Kubernetes, DbGui, Proxmox, Agentic],
        _ => &[Kubernetes],
    }
}

#[tauri::command]
pub async fn respond_to_shell_approval(
    approval_id: String,
    decision: String,      // "deny", "allow_once", "allow_session", "allow_always"
    scope: Option<String>, // "exact" or "command"; only used by the two remembering decisions
    state: State<'_, AppState>,
) -> Result<(), String> {
    if !matches!(
        decision.as_str(),
        "deny" | "allow_once" | "allow_session" | "allow_always"
    ) {
        return Err(format!("Unknown approval decision '{decision}'"));
    }
    // Shell, database, Proxmox and evidence approvals all answer here. Saying
    // no never needs a license.
    let licenses = approval_licenses(&decision);
    if !licenses.is_empty() {
        crate::licensing::guard::require_any(&state, licenses)?;
    }
    if scope
        .as_deref()
        .is_some_and(|s| !matches!(s, "exact" | "command"))
    {
        return Err("Unknown approval scope (use exact or command)".to_string());
    }
    // Retrieve the pending approval channel
    let sender = {
        let mut approvals = state.pending_approvals.lock().await;
        approvals.remove(&approval_id)
    };

    if let Some(sender) = sender {
        let approved = decision != "deny";
        let response = ApprovalResponse {
            approved,
            decision,
            scope,
        };

        // Send response
        sender
            .send(response)
            .map_err(|_| "Failed to send approval response".to_string())?;

        Ok(())
    } else {
        Err("Approval request not found or already responded to".to_string())
    }
}

#[tauri::command]
pub fn list_command_executions(
    issue_id: Option<String>,
    state: State<'_, AppState>,
) -> Result<Vec<CommandExecution>, String> {
    crate::licensing::guard::require(&state, crate::licensing::guard::Entitlement::Kubernetes)?;
    let db = state.db.lock().map_err(|e| e.to_string())?;

    let (query, params_vec): (String, Vec<String>) = if let Some(issue_id) = issue_id {
        (
            "SELECT id, command, tier, approval_status, exit_code, stdout, stderr, execution_time_ms, executed_at
             FROM command_executions
             WHERE issue_id = ?1
             ORDER BY executed_at DESC
             LIMIT 100".to_string(),
            vec![issue_id],
        )
    } else {
        (
            "SELECT id, command, tier, approval_status, exit_code, stdout, stderr, execution_time_ms, executed_at
             FROM command_executions
             ORDER BY executed_at DESC
             LIMIT 100".to_string(),
            vec![],
        )
    };

    let mut stmt = db
        .prepare(&query)
        .map_err(|e| format!("Failed to prepare statement: {e}"))?;

    let params_refs: Vec<&dyn rusqlite::ToSql> = params_vec
        .iter()
        .map(|s| s as &dyn rusqlite::ToSql)
        .collect();

    let executions = stmt
        .query_map(params_refs.as_slice(), |row| {
            Ok(CommandExecution {
                id: row.get(0)?,
                command: row.get(1)?,
                tier: row.get(2)?,
                approval_status: row.get(3)?,
                exit_code: row.get(4)?,
                stdout: row.get(5)?,
                stderr: row.get(6)?,
                execution_time_ms: row.get(7)?,
                executed_at: row.get(8)?,
            })
        })
        .map_err(|e| format!("Failed to query executions: {e}"))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| format!("Failed to collect results: {e}"))?;

    Ok(executions)
}

#[tauri::command]
pub async fn check_kubectl_installed(_state: State<'_, AppState>) -> Result<KubectlStatus, String> {
    crate::licensing::guard::require(&_state, crate::licensing::guard::Entitlement::Kubernetes)?;
    match crate::shell::kubectl::locate_kubectl() {
        Ok(path) => {
            // Try to get version
            let version = tokio::process::Command::new(&path)
                .arg("version")
                .arg("--client")
                .arg("--output=json")
                .output()
                .await
                .ok()
                .and_then(|output| {
                    if output.status.success() {
                        String::from_utf8(output.stdout).ok()
                    } else {
                        None
                    }
                });

            Ok(KubectlStatus {
                installed: true,
                path: Some(path.to_string_lossy().to_string()),
                version,
            })
        }
        Err(_) => Ok(KubectlStatus {
            installed: false,
            path: None,
            version: None,
        }),
    }
}

/// Return the live classifier rule lists so the UI can render them dynamically.
/// The data derives directly from the module-level const arrays in classifier.rs,
/// so any addition or removal there is automatically reflected in the UI.
#[tauri::command]
pub fn get_classifier_rules() -> crate::shell::classifier::ClassifierRules {
    crate::shell::classifier::CommandClassifier::get_rules()
}

// ═══════════════════════════════════════════════════════════════════════════
// PTY Session Management Commands
// ═══════════════════════════════════════════════════════════════════════════

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PtySessionInfo {
    pub id: String,
    pub cluster_id: String,
    pub namespace: String,
    pub pod: String,
    pub container: Option<String>,
    pub session_type: String,
    pub created_at: String,
}

/// Encrypted kubeconfig for an exec/attach session: that of the cluster the
/// pod belongs to, so a same-named pod elsewhere is never reached. Ids that are
/// not saved kubeconfigs fall back to the active one.
fn pod_session_kubeconfig(
    db: &rusqlite::Connection,
    cluster_id: &str,
) -> Result<Option<String>, String> {
    crate::shell::kubeconfig_sync::require_chosen(db, cluster_id)?;
    let content_of = |id: &str| {
        db.query_row(
            "SELECT encrypted_content FROM kubeconfig_files WHERE id = ?1",
            params![id],
            |row| row.get::<_, String>(0),
        )
        .optional()
        .map_err(|e| format!("Failed to query kubeconfig: {e}"))
    };
    if let Some(own) = content_of(cluster_id)? {
        return Ok(Some(own));
    }
    match crate::shell::kubeconfig_sync::default_kubeconfig_id(db)? {
        Some(id) => content_of(&id),
        None => Ok(None),
    }
}

/// Encrypted kubeconfig and name for a shell session: the named one, or the
/// active one.
fn shell_session_kubeconfig(
    db: &rusqlite::Connection,
    kubeconfig_id: Option<&str>,
) -> Result<Option<(String, String)>, String> {
    let id = match kubeconfig_id {
        Some(id) => {
            crate::shell::kubeconfig_sync::require_chosen(db, id)?;
            Some(id.to_string())
        }
        None => crate::shell::kubeconfig_sync::default_kubeconfig_id(db)?,
    };
    id.map(|id| {
        db.query_row(
            "SELECT encrypted_content, name FROM kubeconfig_files WHERE id = ?1",
            params![id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .map_err(|_| format!("No saved kubeconfig with id '{id}'"))
    })
    .transpose()
}

/// Start an interactive kubectl exec session with PTY support
#[tauri::command]
pub async fn start_pty_exec_session(
    app: tauri::AppHandle<crate::AppRuntime>,
    state: State<'_, AppState>,
    cluster_id: String,
    namespace: String,
    pod: String,
    container: Option<String>,
) -> Result<String, String> {
    crate::licensing::guard::require(&state, crate::licensing::guard::Entitlement::Kubernetes)?;
    // The file is removed when the session (or a failed start) drops it.
    let kubeconfig = {
        let db = state.db.lock().map_err(|e| e.to_string())?;
        pod_session_kubeconfig(&db, &cluster_id)?
            .map(|enc| {
                let content = crate::integrations::auth::decrypt_token(&enc)
                    .map_err(|e| format!("Failed to decrypt kubeconfig: {e}"))?;
                crate::shell::session_kubeconfig::write(&content)
            })
            .transpose()?
    };

    let kubectl_path =
        crate::shell::kubectl::locate_kubectl().map_err(|e| format!("kubectl not found: {e}"))?;

    // Start session
    let params = crate::shell::session::SessionParams {
        cluster_id,
        namespace,
        pod,
        container,
        kubectl_path: kubectl_path.to_string_lossy().to_string(),
        kubeconfig,
    };

    let session_id = state
        .pty_sessions
        .start_exec_session(app, params)
        .await
        .map_err(|e| format!("Failed to start exec session: {e}"))?;

    Ok(session_id)
}

/// Start an interactive kubectl attach session with PTY support
#[tauri::command]
pub async fn start_pty_attach_session(
    app: tauri::AppHandle<crate::AppRuntime>,
    state: State<'_, AppState>,
    cluster_id: String,
    namespace: String,
    pod: String,
    container: Option<String>,
) -> Result<String, String> {
    crate::licensing::guard::require(&state, crate::licensing::guard::Entitlement::Kubernetes)?;
    // The file is removed when the session (or a failed start) drops it.
    let kubeconfig = {
        let db = state.db.lock().map_err(|e| e.to_string())?;
        pod_session_kubeconfig(&db, &cluster_id)?
            .map(|enc| {
                let content = crate::integrations::auth::decrypt_token(&enc)
                    .map_err(|e| format!("Failed to decrypt kubeconfig: {e}"))?;
                crate::shell::session_kubeconfig::write(&content)
            })
            .transpose()?
    };

    let kubectl_path =
        crate::shell::kubectl::locate_kubectl().map_err(|e| format!("kubectl not found: {e}"))?;

    // Start session
    let params = crate::shell::session::SessionParams {
        cluster_id,
        namespace,
        pod,
        container,
        kubectl_path: kubectl_path.to_string_lossy().to_string(),
        kubeconfig,
    };

    let session_id = state
        .pty_sessions
        .start_attach_session(app, params)
        .await
        .map_err(|e| format!("Failed to start attach session: {e}"))?;

    Ok(session_id)
}

/// Start a generic interactive shell session (not scoped to any pod), with
/// KUBECONFIG pre-exported if a kubeconfig is resolved. When `kubeconfig_id`
/// is given, that specific saved kubeconfig is used (an error is returned if
/// it doesn't exist, rather than silently falling back — the caller asked
/// for a specific cluster). When omitted, falls back to the active
/// kubeconfig, matching the AI tool-call resolution pattern.
#[tauri::command]
pub async fn start_pty_shell_session(
    app: tauri::AppHandle<crate::AppRuntime>,
    state: State<'_, AppState>,
    kubeconfig_id: Option<String>,
    cwd: Option<String>,
) -> Result<String, String> {
    crate::licensing::guard::require(&state, crate::licensing::guard::Entitlement::Kubernetes)?;

    // Resolve the kubeconfig to export, if any.
    let resolved = {
        let db = state.db.lock().map_err(|e| e.to_string())?;

        let row = shell_session_kubeconfig(&db, kubeconfig_id.as_deref())?;

        match row {
            Some((encrypted, name)) => {
                let content = crate::integrations::auth::decrypt_token(&encrypted)
                    .map_err(|e| format!("Failed to decrypt kubeconfig: {e}"))?;
                Some((crate::shell::session_kubeconfig::write(&content)?, name))
            }
            None => None,
        }
    };

    let (kubeconfig, kubeconfig_label) = resolved.unzip();

    let session_id = state
        .pty_sessions
        .start_shell_session(app, kubeconfig, kubeconfig_label, cwd)
        .await
        .map_err(|e| format!("Failed to start shell session: {e}"))?;

    Ok(session_id)
}

/// Whether interacting with a PTY session of this type requires
/// `Entitlement::Kubernetes`.
///
/// `send_pty_stdin` / `resize_pty_session` / `terminate_pty_session` /
/// `list_pty_sessions` are shared between the Kubernetes-scoped sessions
/// (`exec`/`attach`/`shell`) and the deliberately ungated local terminal
/// (Feature 2), so a blanket entitlement check on those commands is wrong: it
/// would let an unentitled user spawn a real local shell that they can then
/// neither type into, resize, nor terminate — orphaning the child process,
/// since `LocalTerminalTab` tears down via `terminate_pty_session` on unmount.
///
/// A session id that isn't registered needs no authorization: no Kubernetes
/// resource is reachable through it, and the `SessionManager` returns its own
/// "Session not found" error, which is what the caller should see.
fn pty_session_needs_kubernetes(session_type: Option<crate::shell::SessionType>) -> bool {
    matches!(session_type, Some(t) if t.requires_kubernetes_entitlement())
}

/// Pure core of the per-session entitlement decision, factored out so the
/// full session-type × license-state matrix is unit-testable without a live
/// Tauri `State`/`AppHandle<crate::AppRuntime>`.
fn require_for_pty_session(
    license: &crate::licensing::LicenseState,
    session_type: Option<crate::shell::SessionType>,
    enforced: bool,
) -> Result<(), String> {
    if pty_session_needs_kubernetes(session_type) {
        crate::licensing::guard::require_with(
            license,
            crate::licensing::guard::Entitlement::Kubernetes,
            enforced,
        )
    } else {
        Ok(())
    }
}

/// Look the session up and apply [`require_for_pty_session`]'s decision
/// against the live license state. Kubernetes-scoped sessions keep exactly the
/// behavior they had before (`Entitlement::Kubernetes`, same error string).
async fn guard_pty_session(state: &State<'_, AppState>, session_id: &str) -> Result<(), String> {
    let session_type = state
        .pty_sessions
        .get_session(session_id)
        .await
        .map(|s| s.session_type);
    if !pty_session_needs_kubernetes(session_type) {
        // Ungated (local terminal, or an unknown id) — skip all licensing I/O.
        return Ok(());
    }
    let enforced = crate::licensing::is_enforcement_enabled();
    if !enforced {
        return Ok(());
    }
    let license = crate::licensing::guard::current_state(state)?;
    require_for_pty_session(&license, session_type, enforced)
}

/// Send stdin data to a PTY session
#[tauri::command]
pub async fn send_pty_stdin(
    state: State<'_, AppState>,
    session_id: String,
    data: Vec<u8>,
) -> Result<(), String> {
    guard_pty_session(&state, &session_id).await?;
    state
        .pty_sessions
        .send_stdin(&session_id, data)
        .await
        .map_err(|e| format!("Failed to send stdin: {e}"))
}

/// Resize a PTY session
#[tauri::command]
pub async fn resize_pty_session(
    state: State<'_, AppState>,
    session_id: String,
    rows: u16,
    cols: u16,
) -> Result<(), String> {
    guard_pty_session(&state, &session_id).await?;
    state
        .pty_sessions
        .resize_session(&session_id, rows, cols)
        .await
        .map_err(|e| format!("Failed to resize session: {e}"))
}

/// Terminate a PTY session
#[tauri::command]
pub async fn terminate_pty_session(
    state: State<'_, AppState>,
    session_id: String,
) -> Result<(), String> {
    guard_pty_session(&state, &session_id).await?;
    state
        .pty_sessions
        .terminate_session(&session_id)
        .await
        .map_err(|e| format!("Failed to terminate session: {e}"))
}

/// Whether a session of `session_type` is visible to a caller who does (or
/// does not) hold `Entitlement::Kubernetes`. Single source of truth for
/// `list_pty_sessions`' filter, exported to the test module so the tests
/// exercise the production predicate rather than a copy of it.
fn pty_session_visible(session_type: crate::shell::SessionType, k8s_entitled: bool) -> bool {
    k8s_entitled || !session_type.requires_kubernetes_entitlement()
}

/// Prefix `licensing::guard` uses for a genuine entitlement rejection.
/// `entitlement_rejection_prefix_matches_guard_output` pins this to guard's
/// real output so the two can't drift.
const ENTITLEMENT_REQUIRED_PREFIX: &str = "ENTITLEMENT_REQUIRED:";

/// Translate a `guard::require`-style decision into "are k8s sessions visible".
///
/// `guard` returns `Err(String)` for two very different things: a real
/// entitlement rejection (`ENTITLEMENT_REQUIRED:<CODE>`) and an infrastructure
/// failure (poisoned mutex, unreadable license row). Collapsing both with
/// `.is_ok()` made the latter look like "not entitled", so `list_pty_sessions`
/// silently dropped every exec/attach/shell session — the user's sessions
/// appeared to vanish instead of the real error surfacing. Only the rejection
/// maps to `Ok(false)`; anything else propagates.
fn k8s_visibility_from_guard(decision: Result<(), String>) -> Result<bool, String> {
    match decision {
        Ok(()) => Ok(true),
        Err(e) if e.starts_with(ENTITLEMENT_REQUIRED_PREFIX) => Ok(false),
        Err(e) => Err(e),
    }
}

/// List all active PTY sessions
///
/// Filters rather than hard-fails: local-terminal sessions are always visible
/// (that feature is ungated), while the Kubernetes-scoped ones
/// (exec/attach/shell) only appear when the caller holds
/// `Entitlement::Kubernetes`. An unentitled caller therefore still sees — and
/// can manage — its own local terminals instead of getting the whole call
/// rejected.
///
/// A *non*-entitlement failure (e.g. `current_state` failing to read license
/// state) is propagated instead of being treated as "not entitled", so the
/// caller sees the real error rather than a mysteriously shortened list.
#[tauri::command]
pub async fn list_pty_sessions(state: State<'_, AppState>) -> Result<Vec<PtySessionInfo>, String> {
    // Mirror `guard_pty_session`'s explicit sequencing so infrastructure
    // errors stay distinguishable from the entitlement decision itself.
    let k8s_entitled = if crate::licensing::is_enforcement_enabled() {
        let license = crate::licensing::guard::current_state(&state)?;
        k8s_visibility_from_guard(crate::licensing::guard::require_with(
            &license,
            crate::licensing::guard::Entitlement::Kubernetes,
            true,
        ))?
    } else {
        true
    };
    let sessions = state.pty_sessions.list_sessions().await;

    Ok(sessions
        .into_iter()
        .filter(|s| pty_session_visible(s.session_type, k8s_entitled))
        .map(|s| PtySessionInfo {
            id: s.id,
            cluster_id: s.cluster_id,
            namespace: s.namespace,
            pod: s.pod,
            container: s.container,
            session_type: match s.session_type {
                crate::shell::SessionType::Exec => "exec".to_string(),
                crate::shell::SessionType::Attach => "attach".to_string(),
                crate::shell::SessionType::Shell => "shell".to_string(),
                crate::shell::SessionType::LocalTerminal => "local_terminal".to_string(),
            },
            created_at: s.created_at.to_rfc3339(),
        })
        .collect())
}

// ═══════════════════════════════════════════════════════════════════════════
// Local Terminal Tool (Feature 2)
//
// A genuinely generic, local-machine terminal — distinct from the
// Kubernetes-scoped `start_pty_shell_session` above. This command:
// - does NOT export KUBECONFIG (no kubeconfig DB lookup at all)
// - does NOT require any entitlement — it is a plain OS terminal, the same
//   capability any terminal emulator on the user's machine already gives
//   them for free; gating it behind a paid entitlement would not match how
//   this app treats "basic" functionality elsewhere (e.g. Settings/Security,
//   Updater, and License pages are also ungated). Contrast with Kubernetes/
//   Proxmox/DB_GUI/RemoteDesktop, which each guard a genuinely licensed
//   remote-access or specialized-tooling capability this is not.
// - takes an optional `shell_choice` used ONLY on Windows, validated against
//   a fixed allowlist deep in `PtySession::spawn_local_terminal` before it
//   can ever reach `CommandBuilder::new` (command-injection control).
/// Start a local-machine terminal session (Feature 2). `shell_choice` is
/// only consulted on Windows and must be exactly `"cmd"` or `"powershell"`
/// — the frontend is expected to have already shown the user an explicit
/// picker before calling this on Windows. On Linux/macOS it is ignored.
#[tauri::command]
pub async fn start_local_terminal_session(
    app: tauri::AppHandle<crate::AppRuntime>,
    state: State<'_, AppState>,
    shell_choice: Option<String>,
    cwd: Option<String>,
) -> Result<String, String> {
    state
        .pty_sessions
        .start_local_terminal_session(app, shell_choice, cwd)
        .await
        .map_err(|e| format!("Failed to start local terminal session: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::licensing::guard::Entitlement;
    use crate::licensing::LicenseState;
    use crate::shell::SessionType;

    fn unlicensed() -> LicenseState {
        LicenseState::Unlicensed
    }

    fn kube_licensed() -> LicenseState {
        LicenseState::ValidOnline {
            entitlements: vec!["KUBERNETES".to_string()],
            machines_used: 1,
            machines_max: Some(3),
        }
    }

    /// The WARNING this fixes: on a license without KUBERNETES, the ungated
    /// local terminal spawned fine but every command needed to *use* it
    /// (stdin/resize/terminate) failed, orphaning the child process.
    #[test]
    fn pod_session_uses_the_kubeconfig_of_its_own_cluster() {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        crate::db::migrations::run_migrations(&conn).unwrap();
        for (id, active) in [("viewed", 0), ("active", 1)] {
            conn.execute(
                "INSERT INTO kubeconfig_files (id, name, encrypted_content, context, cluster_url, is_active)
                 VALUES (?1, ?1, ?1, 'c', 'u', ?2)",
                rusqlite::params![id, active],
            )
            .unwrap();
        }
        let got = super::pod_session_kubeconfig(&conn, "viewed").unwrap();
        assert_eq!(got.as_deref(), Some("viewed"));
    }

    #[test]
    fn unentitled_caller_may_drive_a_local_terminal_session() {
        assert_eq!(
            require_for_pty_session(&unlicensed(), Some(SessionType::LocalTerminal), true),
            Ok(()),
            "LocalTerminal must be usable without the KUBERNETES entitlement"
        );
    }

    /// ...and this is NOT an entitlement bypass: the k8s-scoped session types
    /// stay gated byte-for-byte as before.
    #[test]
    fn unentitled_caller_still_blocked_from_k8s_scoped_sessions() {
        for st in [SessionType::Exec, SessionType::Attach, SessionType::Shell] {
            assert_eq!(
                require_for_pty_session(&unlicensed(), Some(st), true),
                Err("ENTITLEMENT_REQUIRED:KUBERNETES".to_string()),
                "{st:?} must remain gated on the KUBERNETES entitlement"
            );
        }
    }

    #[test]
    fn entitled_caller_may_drive_every_session_type() {
        for st in [
            SessionType::Exec,
            SessionType::Attach,
            SessionType::Shell,
            SessionType::LocalTerminal,
        ] {
            assert_eq!(
                require_for_pty_session(&kube_licensed(), Some(st), true),
                Ok(())
            );
        }
    }

    #[test]
    fn enforcement_off_opens_every_session_type() {
        for st in [
            SessionType::Exec,
            SessionType::Attach,
            SessionType::Shell,
            SessionType::LocalTerminal,
        ] {
            assert_eq!(
                require_for_pty_session(&unlicensed(), Some(st), false),
                Ok(())
            );
        }
    }

    /// An unknown session id isn't an authorization decision — let the
    /// SessionManager report "Session not found" rather than masking it with
    /// an entitlement error.
    #[test]
    fn unknown_session_is_not_gated() {
        assert!(!pty_session_needs_kubernetes(None));
        assert_eq!(require_for_pty_session(&unlicensed(), None, true), Ok(()));
    }

    /// `list_pty_sessions` filters instead of hard-failing: mirror its filter
    /// predicate over a mixed set and assert an unentitled caller sees only
    /// local terminals while an entitled one sees everything.
    #[test]
    fn list_filter_shows_local_terminals_to_unentitled_callers() {
        let all = [
            SessionType::Exec,
            SessionType::Attach,
            SessionType::Shell,
            SessionType::LocalTerminal,
        ];

        // The *production* predicate `list_pty_sessions` applies.
        let visible = |k8s_entitled: bool| -> Vec<SessionType> {
            all.iter()
                .copied()
                .filter(|t| pty_session_visible(*t, k8s_entitled))
                .collect()
        };

        assert_eq!(visible(false), vec![SessionType::LocalTerminal]);
        assert_eq!(visible(true), all.to_vec());
    }

    /// An entitlement *rejection* is a legitimate "you don't hold KUBERNETES"
    /// decision, so `list_pty_sessions` degrades to local-terminal-only.
    #[test]
    fn entitlement_rejection_filters_k8s_sessions_but_keeps_local_terminals() {
        let decision =
            k8s_visibility_from_guard(Err("ENTITLEMENT_REQUIRED:KUBERNETES".to_string()));
        assert_eq!(decision, Ok(false));

        let k8s_entitled = decision.unwrap();
        assert!(pty_session_visible(
            SessionType::LocalTerminal,
            k8s_entitled
        ));
        for st in [SessionType::Exec, SessionType::Attach, SessionType::Shell] {
            assert!(
                !pty_session_visible(st, k8s_entitled),
                "{st:?} must be filtered out for an unentitled caller"
            );
        }
    }

    /// A holder of the entitlement sees every session type.
    #[test]
    fn granted_entitlement_shows_every_session_type() {
        assert_eq!(k8s_visibility_from_guard(Ok(())), Ok(true));
    }

    /// The bug this fixes: `.is_ok()` collapsed *every* failure mode of
    /// `guard::require` into "not entitled", so a poisoned mutex or an
    /// unreadable license row silently vanished the caller's exec/attach/shell
    /// sessions instead of surfacing the real error. Anything that is not an
    /// `ENTITLEMENT_REQUIRED:` decision must propagate.
    #[test]
    fn non_entitlement_error_propagates_instead_of_silently_filtering() {
        for err in [
            "poisoned lock: license_state",
            "failed to read license row: database is locked",
            "ENTITLEMENT_REQUIREDish but not the prefix",
        ] {
            assert_eq!(
                k8s_visibility_from_guard(Err(err.to_string())),
                Err(err.to_string()),
                "non-entitlement error {err:?} must propagate, not filter"
            );
        }
    }

    /// Sanity-check the constant used by the guard so a rename of the
    /// entitlement code can't silently un-gate exec/attach/shell.
    #[test]
    fn k8s_sessions_gate_on_the_kubernetes_code() {
        assert_eq!(Entitlement::Kubernetes.code(), "KUBERNETES");
    }

    /// Pin `ENTITLEMENT_REQUIRED_PREFIX` to what `guard` actually emits, so a
    /// reworded rejection can't turn every entitlement decision into a
    /// propagated error (or vice versa).
    #[test]
    fn entitlement_rejection_prefix_matches_guard_output() {
        let real =
            crate::licensing::guard::require_with(&unlicensed(), Entitlement::Kubernetes, true)
                .expect_err("unlicensed must be rejected");
        assert!(
            real.starts_with(ENTITLEMENT_REQUIRED_PREFIX),
            "guard emitted {real:?}, which no longer starts with {ENTITLEMENT_REQUIRED_PREFIX:?}"
        );
        assert_eq!(k8s_visibility_from_guard(Err(real)), Ok(false));
    }

    fn db_with_imported_and_manual() -> rusqlite::Connection {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        crate::db::migrations::run_migrations(&conn).unwrap();
        conn.execute_batch(
            "INSERT INTO kubeconfig_files (id, name, encrypted_content, context, source_path)
             VALUES ('imported', 'imported', 'enc', 'c', '/k/config');
             INSERT INTO kubeconfig_files (id, name, encrypted_content, context)
             VALUES ('manual', 'manual', 'enc', 'c');",
        )
        .unwrap();
        conn
    }

    #[test]
    fn pty_sessions_refuse_an_imported_kubeconfig_that_is_not_active() {
        let conn = db_with_imported_and_manual();
        let err = shell_session_kubeconfig(&conn, Some("imported")).unwrap_err();
        assert!(err.contains("Activate"), "{err}");
        assert!(pod_session_kubeconfig(&conn, "imported").is_err());
        assert!(shell_session_kubeconfig(&conn, Some("manual")).is_ok());
        assert!(pod_session_kubeconfig(&conn, "manual").is_ok());
        // Cluster ids that are not saved kubeconfigs are not this check's business.
        assert!(pod_session_kubeconfig(&conn, "other").is_ok());

        crate::shell::kubeconfig_sync::activate(&conn, "imported").unwrap();
        assert!(shell_session_kubeconfig(&conn, Some("imported")).is_ok());
        assert!(pod_session_kubeconfig(&conn, "imported").is_ok());
    }
}

/// Approved-command rules: saved ones and those that last for this session.
#[tauri::command]
pub fn list_shell_allowlist(
    state: State<'_, AppState>,
) -> Result<Vec<crate::shell::allowlist::AllowEntry>, String> {
    crate::licensing::guard::require(&state, crate::licensing::guard::Entitlement::Kubernetes)?;
    let mut entries = {
        let db = state.db.lock().map_err(|e| e.to_string())?;
        crate::shell::allowlist::load_persistent(&db)
    };
    entries.extend(
        state
            .session_allowlist
            .lock()
            .map_err(|e| e.to_string())?
            .iter()
            .cloned(),
    );
    Ok(entries)
}

/// Adds a rule from Settings. Destructive (Tier 3) commands are refused.
#[tauri::command]
pub fn add_shell_allowlist_entry(
    kind: String,
    pattern: String,
    persistent: bool,
    state: State<'_, AppState>,
) -> Result<crate::shell::allowlist::AllowEntry, String> {
    crate::licensing::guard::require(&state, crate::licensing::guard::Entitlement::Kubernetes)?;
    let kind = crate::shell::allowlist::RuleKind::parse(&kind)?;
    if kind == crate::shell::allowlist::RuleKind::Command
        && pattern.trim_start().starts_with("kubectl")
    {
        return Err(
            "kubectl command rules apply to one cluster: choose Always allow in the approval dialog so it is tied to the cluster in use"
                .to_string(),
        );
    }
    let entry = crate::shell::executor::save_rule(
        &state,
        kind,
        &pattern,
        crate::shell::allowlist::ANY_CONTEXT,
        persistent,
    )?;
    crate::shell::executor::audit_allowlist(
        &state,
        "shell_allowlist_added",
        &entry.id,
        serde_json::json!({
            "kind": entry.kind.as_str(),
            "pattern": crate::shell::executor::redact_command(&entry.pattern),
            "context": entry.context, "persistent": entry.persistent, "source": "settings",
        }),
    );
    Ok(entry)
}

#[tauri::command]
pub fn remove_shell_allowlist_entry(id: String, state: State<'_, AppState>) -> Result<(), String> {
    crate::licensing::guard::require(&state, crate::licensing::guard::Entitlement::Kubernetes)?;
    let removed = if id.starts_with("session-") {
        let mut session = state.session_allowlist.lock().map_err(|e| e.to_string())?;
        let before = session.len();
        session.retain(|e| e.id != id);
        session.len() != before
    } else {
        let db = state.db.lock().map_err(|e| e.to_string())?;
        crate::shell::allowlist::delete_persistent(&db, &id)?
    };
    if !removed {
        return Err("That rule no longer exists".to_string());
    }
    crate::shell::executor::audit_allowlist(
        &state,
        "shell_allowlist_removed",
        &id,
        serde_json::json!({}),
    );
    Ok(())
}
