// Command Executor with Approval Flow
//
// This module handles:
// - Command execution with safety tier enforcement
// - User approval flow for Tier 2 commands
// - PII detection and audit logging
// - Timeout protection

use crate::shell::classifier::{mentions_kubectl, tokenize, CommandClassifier, CommandTier};
use crate::state::{AppState, ApprovalResponse};
use rusqlite::params;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use tauri::Emitter;

pub use crate::shell::kubectl::CommandOutput;

const APPROVAL_TIMEOUT: Duration = Duration::from_secs(60);
const COMMAND_TIMEOUT: Duration = Duration::from_secs(30);

/// A shell word: double-quoted, single-quoted, or bare.
const SECRET_VALUE: &str = r#"(?:"(?:[^"\\]|\\.)*"|'[^']*'|[^\s;|&<>"']+)"#;

lazy_static::lazy_static! {
    static ref SECRET_PATTERNS: Vec<regex::Regex> = [
        // --token x, --password=x, --client-secret x, --from-literal=k=v
        r#"(?i)((?:^|[\s"'])--?(?:[a-z0-9-]*(?:token|password|passwd|secret|api-?key|client-key-data)|from-literal)(?:=|\s+))VALUE"#,
        // PGPASSWORD=x, API_TOKEN=x
        r#"(?i)(\b[a-z0-9_]*(?:token|password|passwd|secret|api_?key)[a-z0-9_]*=)VALUE"#,
        // curl -u user:x
        r#"((?:^|\s)(?:-u|--user)(?:=|\s+)["']?[^\s:"']+:)[^\s"';|&]+"#,
        // Authorization headers
        r#"(?i)(\b(?:bearer|authorization:\s*(?:basic|token|apikey))\s+)[^\s"';]+"#,
        // scheme://user:x@host
        r#"(://[^/\s:@"']+:)[^@\s/"']+"#,
        // Tools whose short flags carry a password
        r#"(\b(?:sshpass|docker\s+login)\b[^;|&]*?\s-p\s*)VALUE"#,
        r#"(\bldap[a-z]+\b[^;|&]*?\s-w\s+)VALUE"#,
        r#"(\b(?:mysql|mysqldump|mariadb)\b[^;|&]*?\s-p)VALUE"#,
    ]
    .iter()
    .map(|p| regex::Regex::new(&p.replace("VALUE", SECRET_VALUE)).expect("valid secret pattern"))
    .collect();
}

/// Mask secret values before a command is logged, stored or echoed in an error.
/// The command that is executed is never changed.
pub(crate) fn redact_command(command: &str) -> String {
    SECRET_PATTERNS
        .iter()
        .fold(command.to_string(), |text, pattern| {
            pattern.replace_all(&text, "${1}[REDACTED]").into_owned()
        })
}

pub async fn execute_with_approval(
    command: &str,
    app_handle: &tauri::AppHandle<crate::AppRuntime>,
    state: &AppState,
    kubeconfig_id: Option<&str>,
    working_dir: Option<&str>,
    issue_id: Option<&str>,
) -> Result<CommandOutput, String> {
    // Step 1: Classify command
    let classifier = CommandClassifier::new();
    let classification = classifier.classify(command);
    // Everything below except approval and execution sees the redacted form.
    let safe_command = redact_command(command);
    let safe_reasoning = redact_command(&classification.reasoning);

    tracing::info!(
        command = %safe_command,
        tier = ?classification.tier,
        reasoning = %safe_reasoning,
        "Command classified"
    );

    // A rule is bound to the cluster the command will really use, not "whatever is default".
    let effective_kubeconfig = kubeconfig_id.map(str::to_string).or_else(|| {
        state.db.lock().ok().and_then(|db| {
            crate::shell::kubeconfig_sync::ai_default_kubeconfig_id(&db)
                .ok()
                .flatten()
        })
    });
    let ctx = crate::shell::allowlist::RunContext {
        kubeconfig_id: effective_kubeconfig,
        working_dir: working_dir.map(str::to_string),
        mentions_kubectl: mentions_kubectl(command),
    };

    // Step 2: Match on tier
    let mut approved_by_rule = false;
    match classification.tier {
        CommandTier::Tier3 => {
            // Always deny
            tracing::warn!(
                command = %safe_command,
                reasoning = %safe_reasoning,
                "Command denied (Tier 3)"
            );
            return Err(format!(
                "Command denied: {safe_command} (Tier 3: {safe_reasoning})"
            ));
        }
        CommandTier::Tier2 => {
            if let Some(rule_ids) = covering_rule_ids(state, command, &classification, &ctx) {
                // A rule the user created covers every part that needs approval.
                note_rules_used(state, &rule_ids, &safe_command);
                approved_by_rule = true;
            } else {
                // Require approval
                let response =
                    request_decision(command, &classification, app_handle, state, Some(&ctx))
                        .await?;

                if !response.approved {
                    tracing::warn!(command = %safe_command, "Command denied by user");
                    return Err(format!("Command denied by user: {safe_command}"));
                }
                remember_approval(state, command, &classification, &response, &ctx);
            }
        }
        CommandTier::Tier1 => {
            // Auto-execute (no approval needed)
            tracing::info!(command = %safe_command, "Auto-executing Tier 1 command");
        }
    }

    // Step 3: Execute command (Tier 1 or approved Tier 2)
    let start_time = Instant::now();
    let output = execute_command(command, kubeconfig_id, working_dir, state).await?;
    let execution_time_ms = start_time.elapsed().as_millis() as i64;

    // Step 4: Record execution in database
    let approval_status = match classification.tier {
        CommandTier::Tier1 => "auto",
        CommandTier::Tier2 if approved_by_rule => "approved_by_rule",
        CommandTier::Tier2 => "approved",
        CommandTier::Tier3 => unreachable!(),
    };

    record_execution(
        command,
        classification.tier.to_tier_number(),
        approval_status,
        kubeconfig_id,
        &output,
        execution_time_ms,
        issue_id,
        state,
    )?;

    // Step 5: Audit log
    write_audit_log(command, &output, state)?;

    Ok(output)
}

/// Requests interactive approval for a Tier 2 action via the same
/// approval-channel mechanism used for shell commands — reused by the
/// database tool-call dispatcher (`commands/ai.rs`) for Tier 2 SQL/query
/// approval, since `ShellApprovalModal.tsx` only ever displays generic
/// "Command:" text and doesn't assume shell-specific semantics.
pub(crate) async fn request_approval(
    command: &str,
    classification: &crate::shell::classifier::ClassificationResult,
    app_handle: &tauri::AppHandle<crate::AppRuntime>,
    state: &AppState,
) -> Result<bool, String> {
    // Database and Proxmox approvals reuse this dialog but cannot be remembered.
    request_decision(command, classification, app_handle, state, None)
        .await
        .map(|r| r.approved)
}

/// Asks the user and returns their full answer. A `ctx` offers the "Allow for Session"
/// and "Always allow" choices (shell commands only) and shows where the command runs.
pub(crate) async fn request_decision(
    command: &str,
    classification: &crate::shell::classifier::ClassificationResult,
    app_handle: &tauri::AppHandle<crate::AppRuntime>,
    state: &AppState,
    ctx: Option<&crate::shell::allowlist::RunContext>,
) -> Result<ApprovalResponse, String> {
    let can_remember = ctx.is_some();
    // Generate approval ID
    let approval_id = uuid::Uuid::now_v7().to_string();

    // Create oneshot channel
    let (sender, receiver) = tokio::sync::oneshot::channel::<ApprovalResponse>();

    // Store channel
    {
        let mut approvals = state.pending_approvals.lock().await;
        approvals.insert(approval_id.clone(), sender);
    }

    // Emit approval event to frontend
    #[derive(Clone, serde::Serialize)]
    struct ApprovalRequest {
        approval_id: String,
        command: String,
        tier: i32,
        reasoning: String,
        risk_factors: Vec<String>,
        can_remember: bool,
        command_rules: Vec<String>,
        kubeconfig_id: Option<String>,
        working_dir: Option<String>,
    }

    let request = ApprovalRequest {
        approval_id: approval_id.clone(),
        command: command.to_string(),
        tier: classification.tier.to_tier_number(),
        reasoning: classification.reasoning.clone(),
        risk_factors: classification.risk_factors.clone(),
        can_remember,
        command_rules: if can_remember {
            crate::shell::allowlist::offered_command_rules(classification)
        } else {
            Vec::new()
        },
        kubeconfig_id: ctx.and_then(|c| c.kubeconfig_id.clone()),
        working_dir: ctx.and_then(|c| c.working_dir.clone()),
    };

    app_handle
        .emit("shell:approval-needed", request)
        .map_err(|e| format!("Failed to emit approval event: {e}"))?;

    // Wait for response with timeout
    match tokio::time::timeout(APPROVAL_TIMEOUT, receiver).await {
        Ok(Ok(response)) => Ok(response),
        Ok(Err(_)) => Err("Approval channel closed".to_string()),
        Err(_) => {
            // Timeout - clean up
            let mut approvals = state.pending_approvals.lock().await;
            approvals.remove(&approval_id);
            Err("Approval request timed out".to_string())
        }
    }
}

/// Session rules plus saved rules. This is an approval gate, so it fails CLOSED: a lock that is
/// poisoned is logged and its rules are not applied, which only ever costs the user an extra
/// approval prompt. A poisoned session list is deliberately NOT read: the other session-allowlist
/// paths (list, remove, save) fail on poison, so honouring it would keep approving commands
/// through rules the user can neither see nor revoke. A poisoned DB lock only loses the saved rules.
fn gather_allow_entries(
    session: &std::sync::Mutex<Vec<crate::shell::allowlist::AllowEntry>>,
    db: &std::sync::Mutex<rusqlite::Connection>,
) -> Vec<crate::shell::allowlist::AllowEntry> {
    let mut entries = match session.lock() {
        Ok(g) => g.clone(),
        Err(_) => {
            tracing::warn!(
                "Session allowlist lock was poisoned; session approvals were not applied"
            );
            Vec::new()
        }
    };
    match db.lock() {
        Ok(db) => entries.extend(crate::shell::allowlist::load_persistent(&db)),
        Err(e) => tracing::warn!(
            error = %e,
            "Could not lock the database; saved approved-command rules were not applied"
        ),
    }
    entries
}

/// Ids of the saved or session rules that let `command` run without asking.
fn covering_rule_ids(
    state: &AppState,
    command: &str,
    classification: &crate::shell::classifier::ClassificationResult,
    ctx: &crate::shell::allowlist::RunContext,
) -> Option<Vec<String>> {
    let entries = gather_allow_entries(&state.session_allowlist, &state.db);
    crate::shell::allowlist::covering_rules(&entries, command, classification, ctx)
}

pub(crate) fn audit_allowlist(
    state: &AppState,
    action: &str,
    entity_id: &str,
    details: serde_json::Value,
) {
    let result = state.db.lock().map_err(|e| e.to_string()).and_then(|db| {
        crate::audit::log::write_audit_event(
            &db,
            action,
            "shell_allowlist",
            entity_id,
            &details.to_string(),
        )
        .map_err(|e| e.to_string())
    });
    if let Err(e) = result {
        tracing::error!(error = %e, action, "Failed to write the approved-commands audit entry");
    }
}

fn note_rules_used(state: &AppState, ids: &[String], safe_command: &str) {
    if let Ok(mut session) = state.session_allowlist.lock() {
        for entry in session.iter_mut().filter(|e| ids.contains(&e.id)) {
            entry.use_count += 1;
            entry.last_used_at = Some(chrono::Utc::now().to_rfc3339());
        }
    }
    if let Ok(db) = state.db.lock() {
        crate::shell::allowlist::record_use(&db, ids);
    }
    audit_allowlist(
        state,
        "shell_allowlist_used",
        &ids.join(","),
        serde_json::json!({ "command": safe_command, "rules": ids }),
    );
    tracing::info!(command = %safe_command, "Tier 2 command ran under an approved-command rule");
}

/// Saves what the user chose to remember when they approved a command.
fn remember_approval(
    state: &AppState,
    command: &str,
    classification: &crate::shell::classifier::ClassificationResult,
    response: &ApprovalResponse,
    ctx: &crate::shell::allowlist::RunContext,
) {
    use crate::shell::allowlist::{self, RuleKind};
    let persistent = match response.decision.as_str() {
        "allow_always" => true,
        "allow_session" => false,
        _ => return,
    };
    let mut rules: Vec<(RuleKind, String)> = Vec::new();
    if response.scope.as_deref() == Some("command") {
        rules.extend(
            allowlist::offered_command_rules(classification)
                .into_iter()
                .map(|r| (RuleKind::Command, r)),
        );
    }
    if rules.is_empty() {
        rules.push((RuleKind::Exact, command.trim().to_string()));
    }
    for (kind, pattern) in rules {
        match save_rule(state, kind, &pattern, &ctx.context_for(kind), persistent) {
            Ok(entry) => audit_allowlist(
                state,
                "shell_allowlist_added",
                &entry.id,
                serde_json::json!({
                    "kind": kind.as_str(), "pattern": redact_command(&entry.pattern),
                    "context": entry.context, "persistent": persistent, "source": "approval",
                }),
            ),
            Err(e) => tracing::warn!(error = %e, "Approval not remembered"),
        }
    }
}

/// Stores a rule for the session or permanently, after validating it.
pub(crate) fn save_rule(
    state: &AppState,
    kind: crate::shell::allowlist::RuleKind,
    pattern: &str,
    context: &str,
    persistent: bool,
) -> Result<crate::shell::allowlist::AllowEntry, String> {
    use crate::shell::allowlist;
    if persistent {
        let db = state.db.lock().map_err(|e| e.to_string())?;
        return allowlist::insert_persistent(&db, kind, pattern, context);
    }
    let entry = allowlist::new_session_entry(kind, pattern, context)?;
    let mut session = state.session_allowlist.lock().map_err(|e| e.to_string())?;
    if let Some(existing) = session
        .iter()
        .find(|e| e.kind == entry.kind && e.pattern == entry.pattern && e.context == entry.context)
    {
        return Ok(existing.clone());
    }
    session.push(entry.clone());
    Ok(entry)
}

/// How a command is run.
enum Plan {
    /// Exactly one kubectl command: run the binary directly, without a shell.
    Kubectl(Vec<String>),
    Shell {
        uses_kubectl: bool,
    },
}

fn plan_execution(command: &str) -> Plan {
    let tokens = tokenize(command);
    let lone = !(tokens.has_separator
        || tokens.has_redirect
        || tokens.has_substitution
        || tokens.has_comment
        || tokens.has_subshell
        || tokens.has_ambiguous_quoting
        || tokens.unbalanced);

    if let [segment] = tokens.segments.as_slice() {
        if lone && segment.words.first().is_some_and(|w| w == "kubectl") {
            // Backslashes are path separators on Windows, not escapes.
            let args = if cfg!(windows) {
                command
                    .split_whitespace()
                    .skip(1)
                    .map(String::from)
                    .collect()
            } else {
                segment.words[1..].to_vec()
            };
            return Plan::Kubectl(args);
        }
    }

    Plan::Shell {
        uses_kubectl: mentions_kubectl(command),
    }
}

/// Directory holding a `kubectl` name for a binary that has another one.
struct KubectlShim(PathBuf);

impl Drop for KubectlShim {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Put `kubectl` at the front of the shell's PATH, so a compound command runs
/// the same binary as the direct path, including a bundled sidecar.
fn expose_kubectl(
    cmd: &mut tokio::process::Command,
    kubectl: &Path,
) -> Result<Option<KubectlShim>, String> {
    let kubectl = kubectl
        .canonicalize()
        .map_err(|e| format!("Failed to resolve kubectl: {e}"))?;
    let name = format!("kubectl{}", std::env::consts::EXE_SUFFIX);

    #[cfg(unix)]
    let (dir, shim) = {
        let shim = KubectlShim(
            std::env::temp_dir().join(format!("trcaa-kubectl-{}", uuid::Uuid::now_v7())),
        );
        std::fs::create_dir(&shim.0)
            .and_then(|()| std::os::unix::fs::symlink(&kubectl, shim.0.join(&name)))
            .map_err(|e| format!("Failed to expose kubectl: {e}"))?;
        (shim.0.clone(), Some(shim))
    };
    // Windows needs no alias when the binary already has the right name.
    #[cfg(not(unix))]
    let (dir, shim) = match kubectl.parent() {
        Some(parent) if kubectl.file_name().is_some_and(|f| f == name.as_str()) => {
            (parent.to_path_buf(), None)
        }
        _ => return Ok(None),
    };

    let existing = std::env::var_os("PATH").unwrap_or_default();
    let path = std::env::join_paths(std::iter::once(dir).chain(std::env::split_paths(&existing)))
        .map_err(|e| format!("Failed to build PATH: {e}"))?;
    cmd.env("PATH", path);
    Ok(shim)
}

async fn run_shell(
    command: &str,
    kubeconfig: Option<&Path>,
    kubectl: Option<&Path>,
    working_dir: Option<&str>,
) -> Result<CommandOutput, String> {
    #[cfg(target_os = "windows")]
    let mut cmd = {
        let mut c = tokio::process::Command::new("cmd");
        c.arg("/C").arg(command);
        c
    };

    #[cfg(not(target_os = "windows"))]
    let mut cmd = {
        let mut c = tokio::process::Command::new("sh");
        c.arg("-c").arg(command);
        c
    };

    if let Some(dir) = working_dir {
        cmd.current_dir(dir);
    }

    if let Some(path) = kubeconfig {
        cmd.env("KUBECONFIG", path);
        cmd.env_remove("AWS_ACCESS_KEY_ID");
        cmd.env_remove("AWS_SECRET_ACCESS_KEY");
    }
    let _shim = match kubectl {
        Some(kubectl) => expose_kubectl(&mut cmd, kubectl)?,
        None => None,
    };

    // Execute with timeout; a command that exceeds it is killed, not abandoned.
    cmd.kill_on_drop(true);
    let start = Instant::now();
    let output = tokio::time::timeout(COMMAND_TIMEOUT, cmd.output())
        .await
        .map_err(|_| "Command execution timed out".to_string())?
        .map_err(|e| format!("Failed to execute command: {e}"))?;
    let execution_time_ms = start.elapsed().as_millis() as u64;

    Ok(CommandOutput {
        exit_code: output.status.code().unwrap_or(-1),
        stdout: String::from_utf8_lossy(&output.stdout).to_string(),
        stderr: String::from_utf8_lossy(&output.stderr).to_string(),
        execution_time_ms,
    })
}

/// The requested kubeconfig, else the active one. Errors rather than letting
/// kubectl fall back to the ambient configuration.
fn resolve_kubeconfig(
    kubeconfig_id: Option<&str>,
    state: &AppState,
) -> Result<Option<TempKubeconfig>, String> {
    match kubeconfig_id {
        Some(id) => {
            // Checked again here: the entry may have changed while the command
            // waited for approval.
            {
                let db = state.db.lock().map_err(|e| e.to_string())?;
                crate::shell::kubeconfig_sync::ai_may_use(&db, id)?;
            }
            get_kubeconfig_path(id, state).map(Some)
        }
        None => get_active_kubeconfig_path(state),
    }
}

async fn execute_command(
    command: &str,
    kubeconfig_id: Option<&str>,
    working_dir: Option<&str>,
    state: &AppState,
) -> Result<CommandOutput, String> {
    match plan_execution(command) {
        Plan::Kubectl(args) => {
            let kubeconfig = resolve_kubeconfig(kubeconfig_id, state)?;
            let path = kubeconfig.as_ref().map(|p| p.0.to_string_lossy());
            crate::shell::kubectl::execute_kubectl(&args, path.as_deref(), working_dir).await
        }
        Plan::Shell { uses_kubectl } => {
            // Only a command that runs kubectl is given credentials.
            let kubeconfig = if uses_kubectl {
                resolve_kubeconfig(kubeconfig_id, state)?
            } else {
                None
            };
            // Without kubectl the shell reports it as missing itself.
            let kubectl = uses_kubectl
                .then(|| crate::shell::kubectl::locate_kubectl().ok())
                .flatten();
            run_shell(
                command,
                kubeconfig.as_ref().map(|k| k.0.as_path()),
                kubectl.as_deref(),
                working_dir,
            )
            .await
        }
    }
}

/// Temp kubeconfig removed once the command that needed it has finished.
struct TempKubeconfig(std::path::PathBuf);

impl Drop for TempKubeconfig {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn get_kubeconfig_path(kubeconfig_id: &str, state: &AppState) -> Result<TempKubeconfig, String> {
    // Retrieve encrypted kubeconfig from database
    let encrypted_content = {
        let db = state.db.lock().map_err(|e| e.to_string())?;
        db.query_row(
            "SELECT encrypted_content FROM kubeconfig_files WHERE id = ?1",
            params![kubeconfig_id],
            |row| row.get::<_, String>(0),
        )
        .map_err(|e| format!("Kubeconfig not found: {e}"))?
    };

    // Decrypt kubeconfig content
    let decrypted_content = crate::integrations::auth::decrypt_token(&encrypted_content)?;

    // Write to secure temp file
    let temp = TempKubeconfig(
        std::env::temp_dir().join(format!("kubeconfig-exec-{}.yaml", uuid::Uuid::now_v7())),
    );
    crate::shell::kubeconfig::write_kubeconfig_file(&temp.0, &decrypted_content)?;

    Ok(temp)
}

fn get_active_kubeconfig_path(state: &AppState) -> Result<Option<TempKubeconfig>, String> {
    let active_id = {
        let db = state.db.lock().map_err(|e| e.to_string())?;
        crate::shell::kubeconfig_sync::ai_default_kubeconfig_id(&db)?
    };

    active_id
        .map(|id| get_kubeconfig_path(&id, state))
        .transpose()
}

fn issue_exists(db: &rusqlite::Connection, issue_id: &str) -> bool {
    db.query_row(
        "SELECT EXISTS(SELECT 1 FROM issues WHERE id = ?1)",
        params![issue_id],
        |r| r.get::<_, bool>(0),
    )
    .unwrap_or(false)
}

#[allow(clippy::too_many_arguments)] // one flat audit row; a struct would only restate the columns
fn record_execution(
    command: &str,
    tier: i32,
    approval_status: &str,
    kubeconfig_id: Option<&str>,
    output: &CommandOutput,
    execution_time_ms: i64,
    issue_id: Option<&str>,
    state: &AppState,
) -> Result<(), String> {
    let id = uuid::Uuid::now_v7().to_string();

    let db = state.db.lock().map_err(|e| e.to_string())?;
    // The subselect below deliberately stores NULL for an issue that no longer
    // exists (the column is nullable) so recording never fails; surface the lost
    // link instead of dropping it silently.
    if let Some(iid) = issue_id {
        if !issue_exists(&db, iid) {
            tracing::warn!(
                issue_id = iid,
                "Recording command execution without an issue link: issue not found"
            );
        }
    }
    db.execute(
        "INSERT INTO command_executions (id, issue_id, command, tier, approval_status, kubeconfig_id, exit_code, stdout, stderr, execution_time_ms)
         VALUES (?1, (SELECT id FROM issues WHERE id = ?10), ?2, ?3, ?4, (SELECT id FROM kubeconfig_files WHERE id = ?5), ?6, ?7, ?8, ?9)",
        params![
            &id,
            redact_command(command),
            tier,
            approval_status,
            kubeconfig_id,
            output.exit_code,
            &output.stdout,
            &output.stderr,
            execution_time_ms,
            issue_id,
        ],
    )
    .map_err(|e| format!("Failed to record execution: {e}"))?;

    Ok(())
}

fn write_audit_log(command: &str, output: &CommandOutput, state: &AppState) -> Result<(), String> {
    let db = state.db.lock().map_err(|e| e.to_string())?;

    let command = redact_command(command);
    let details = serde_json::json!({
        "command": &command,
        "exit_code": output.exit_code,
    });

    crate::audit::log::write_audit_event(
        &db,
        "shell_command_execution",
        "shell_command",
        &command,
        &details.to_string(),
    )
    .map_err(|e| format!("Audit log failed: {e}"))?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{
        gather_allow_entries, issue_exists, plan_execution, redact_command, run_shell, Plan,
    };
    use crate::shell::allowlist::{AllowEntry, RuleKind};
    use std::sync::{Arc, Mutex};

    fn mem_db() -> rusqlite::Connection {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        crate::db::migrations::run_migrations(&conn).unwrap();
        conn
    }

    #[test]
    fn issue_exists_reports_present_and_missing_issues() {
        let conn = mem_db();
        conn.execute("INSERT INTO issues (id, title) VALUES ('i1', 't')", [])
            .unwrap();
        assert!(issue_exists(&conn, "i1"));
        assert!(!issue_exists(&conn, "missing"));
    }

    #[test]
    fn poisoned_session_allowlist_is_not_honoured_but_saved_rules_still_apply() {
        let entry = |id: &str| AllowEntry {
            id: id.into(),
            kind: RuleKind::Exact,
            pattern: "kubectl get pods".into(),
            persistent: false,
            context: "*".into(),
            created_at: "now".into(),
            last_used_at: None,
            use_count: 0,
        };
        let session = Arc::new(Mutex::new(vec![entry("s1")]));
        let s2 = session.clone();
        let _ = std::thread::spawn(move || {
            let _g = s2.lock().unwrap();
            panic!("poison");
        })
        .join();
        assert!(session.lock().is_err());

        let conn = mem_db();
        crate::shell::allowlist::insert_persistent(
            &conn,
            RuleKind::Exact,
            "systemctl restart nginx",
            "*",
        )
        .unwrap();
        let db = Mutex::new(conn);
        let ids: Vec<String> = gather_allow_entries(&session, &db)
            .into_iter()
            .map(|e| e.id)
            .collect();
        // Fail closed: a poisoned session list is treated as empty (the user is asked again) instead of
        // silently honouring rules that the settings screen can no longer show or revoke.
        assert_eq!(ids.len(), 1, "{ids:?}");
        assert!(
            !ids.contains(&"s1".to_string()),
            "poisoned session rule must not be honoured: {ids:?}"
        );
    }

    #[test]
    fn test_redact_secret_flag_values() {
        for cmd in [
            "kubectl get pods --token=s3cr3t",
            "kubectl get pods --token s3cr3t",
            "kubectl get pods --token \"s3cr3t value\"",
            "tool --password='s3cr3t' run",
            "tool --client-secret s3cr3t",
            "tool --api-key=s3cr3t",
            "kubectl create secret generic a --from-literal=key=s3cr3t",
            "curl -u admin:s3cr3t http://x",
            "curl --user=admin:s3cr3t http://x",
            "curl -H 'Authorization: Bearer s3cr3t' http://x",
            "PGPASSWORD=s3cr3t psql",
            "API_TOKEN=s3cr3t ./run",
            "sshpass -p s3cr3t ssh host",
            "ldapsearch -x -w s3cr3t -b dc=x",
            "mysql -u root -ps3cr3t db",
        ] {
            let out = redact_command(cmd);
            assert!(!out.contains("s3cr3t"), "{cmd:?} => {out:?}");
            assert!(out.contains("[REDACTED]"), "{cmd:?} => {out:?}");
        }
    }

    #[test]
    fn test_redact_keeps_harmless_commands() {
        for cmd in [
            "kubectl get pods -n prod -o wide",
            "kubectl get secret my-token -o yaml",
            "mkdir -p /tmp/a",
            "ss -u",
            "grep -w word file",
        ] {
            assert_eq!(redact_command(cmd), cmd);
        }
        assert_eq!(
            redact_command("a --token=x; ls"),
            "a --token=[REDACTED]; ls"
        );
    }

    #[test]
    fn test_only_a_lone_kubectl_command_skips_the_shell() {
        let direct = |cmd: &str| match plan_execution(cmd) {
            Plan::Kubectl(args) => Some(args),
            Plan::Shell { .. } => None,
        };
        assert_eq!(direct("kubectl get pods").unwrap(), ["get", "pods"]);
        assert_eq!(
            direct("  kubectl exec p -- sh -c \"a; b\"").unwrap(),
            ["exec", "p", "--", "sh", "-c", "a; b"]
        );
        for cmd in [
            "kubectl get pods; echo --server=https://x",
            "kubectl get pods | grep --kubeconfig=/f",
            "kubectl get pods && ls",
            "kubectl get pods & ls",
            "kubectl get pods\nls",
            "kubectl get pods > out",
            "kubectl get pods # --server=x",
            "kubectl get pods $(ls)",
            "kubectl get pods \"unterminated",
            "ls; kubectl get pods",
        ] {
            assert!(
                matches!(plan_execution(cmd), Plan::Shell { uses_kubectl: true }),
                "{cmd:?}"
            );
        }
        for cmd in ["ls -la", "ls; pwd"] {
            assert!(
                matches!(
                    plan_execution(cmd),
                    Plan::Shell {
                        uses_kubectl: false
                    }
                ),
                "{cmd:?}"
            );
        }
        for cmd in ["ls; kube\"\"ctl get pods", "ls | xargs kubectl get"] {
            assert!(
                matches!(plan_execution(cmd), Plan::Shell { uses_kubectl: true }),
                "{cmd:?}"
            );
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn test_shell_reaches_bundled_kubectl_with_selected_kubeconfig() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().unwrap();
        // Bundled sidecars carry a target-triple suffix.
        let bundled = dir.path().join("kubectl-x86_64-test");
        std::fs::write(&bundled, "#!/bin/sh\necho \"fake:$KUBECONFIG:$*\"\n").unwrap();
        std::fs::set_permissions(&bundled, std::fs::Permissions::from_mode(0o755)).unwrap();

        let output = run_shell(
            "echo first; kubectl get pods",
            Some(std::path::Path::new("/selected/config")),
            Some(&bundled),
            None,
        )
        .await
        .unwrap();

        assert_eq!(output.stdout, "first\nfake:/selected/config:get pods\n");
    }

    // Note: These tests will require mock AppState setup
    // For now, they're placeholders

    #[tokio::test]
    #[ignore] // Requires full app setup
    async fn test_tier1_immediate_execution() {
        // TODO: Test that Tier 1 commands execute immediately
    }

    #[tokio::test]
    #[ignore] // Requires event system
    async fn test_tier2_emits_approval_event() {
        // TODO: Test that Tier 2 commands emit approval event
    }

    #[tokio::test]
    #[ignore] // Requires full app setup
    async fn test_tier3_immediate_denial() {
        // TODO: Test that Tier 3 commands are denied immediately
    }

    #[tokio::test]
    #[ignore] // Requires timeout setup
    async fn test_approval_timeout() {
        // TODO: Test that approval requests timeout after 60s
    }
}
