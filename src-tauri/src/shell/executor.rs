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
    app_handle: &tauri::AppHandle,
    state: &AppState,
    kubeconfig_id: Option<&str>,
    working_dir: Option<&str>,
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

    // Step 2: Match on tier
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
            // Require approval
            let approved = request_approval(command, &classification, app_handle, state).await?;

            if !approved {
                tracing::warn!(command = %safe_command, "Command denied by user");
                return Err(format!("Command denied by user: {safe_command}"));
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
    app_handle: &tauri::AppHandle,
    state: &AppState,
) -> Result<bool, String> {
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
    }

    let request = ApprovalRequest {
        approval_id: approval_id.clone(),
        command: command.to_string(),
        tier: classification.tier.to_tier_number(),
        reasoning: classification.reasoning.clone(),
        risk_factors: classification.risk_factors.clone(),
    };

    app_handle
        .emit("shell:approval-needed", request)
        .map_err(|e| format!("Failed to emit approval event: {e}"))?;

    // Wait for response with timeout
    match tokio::time::timeout(APPROVAL_TIMEOUT, receiver).await {
        Ok(Ok(response)) => Ok(response.approved),
        Ok(Err(_)) => Err("Approval channel closed".to_string()),
        Err(_) => {
            // Timeout - clean up
            let mut approvals = state.pending_approvals.lock().await;
            approvals.remove(&approval_id);
            Err("Approval request timed out".to_string())
        }
    }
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

fn record_execution(
    command: &str,
    tier: i32,
    approval_status: &str,
    kubeconfig_id: Option<&str>,
    output: &CommandOutput,
    execution_time_ms: i64,
    state: &AppState,
) -> Result<(), String> {
    let id = uuid::Uuid::now_v7().to_string();

    let db = state.db.lock().map_err(|e| e.to_string())?;
    db.execute(
        "INSERT INTO command_executions (id, command, tier, approval_status, kubeconfig_id, exit_code, stdout, stderr, execution_time_ms)
         VALUES (?1, ?2, ?3, ?4, (SELECT id FROM kubeconfig_files WHERE id = ?5), ?6, ?7, ?8, ?9)",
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
    use super::{plan_execution, redact_command, run_shell, Plan};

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
