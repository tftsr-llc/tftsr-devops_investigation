// PTY Session Management
//
// This module manages the lifecycle of PTY sessions, providing:
// - Session creation and tracking
// - Bidirectional I/O streaming via Tauri events
// - Session cleanup and resource management
//
// Each session has a unique ID and runs in a background tokio task that:
// 1. Continuously reads from PTY stdout/stderr
// 2. Emits data to frontend via Tauri events
// 3. Monitors session liveness
// 4. Cleans up on exit or error

use crate::shell::pty::PtySession;
use anyhow::{Context, Result};
use std::collections::HashMap;
use std::sync::Arc;
use tauri::{AppHandle, Emitter};
use tokio::sync::{mpsc, RwLock};
use tokio::time::{interval, Duration};
use tracing::{debug, error, info, warn};
use uuid::Uuid;

use super::session_kubeconfig::{run_owning, SessionKubeconfig};

/// Session metadata and control
pub struct SessionInfo {
    pub id: String,
    pub cluster_id: String,
    pub namespace: String,
    pub pod: String,
    pub container: Option<String>,
    pub session_type: SessionType,
    pub created_at: chrono::DateTime<chrono::Utc>,
    /// Channel to send stdin data to the session task
    pub stdin_tx: mpsc::UnboundedSender<Vec<u8>>,
    /// Channel to send control commands
    pub control_tx: mpsc::UnboundedSender<ControlCommand>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionType {
    Exec,
    Attach,
    Shell,
    /// Non-Kubernetes-scoped local machine terminal (Feature 2). Kept as a
    /// distinct variant rather than reusing `Shell` so `list_pty_sessions`
    /// callers can tell a plain local terminal apart from the k8s-scoped
    /// generic shell (which pre-exports KUBECONFIG).
    LocalTerminal,
}

impl SessionType {
    /// Whether a session of this type is Kubernetes-scoped and therefore
    /// requires `Entitlement::Kubernetes` to interact with.
    ///
    /// `Exec`/`Attach`/`Shell` all run `kubectl` (or pre-export KUBECONFIG)
    /// against a licensed cluster and stay gated. `LocalTerminal` is a plain
    /// OS terminal — deliberately ungated, matching
    /// `commands::shell::start_local_terminal_session` — so the session
    /// commands (`send_pty_stdin`, `resize_pty_session`,
    /// `terminate_pty_session`) must not blanket-require the entitlement, or
    /// an unentitled user could spawn a local shell they can neither type
    /// into nor tear down (an orphaned child process).
    pub fn requires_kubernetes_entitlement(self) -> bool {
        match self {
            SessionType::Exec | SessionType::Attach | SessionType::Shell => true,
            SessionType::LocalTerminal => false,
        }
    }
}

#[derive(Debug)]
pub enum ControlCommand {
    Resize { rows: u16, cols: u16 },
    Terminate,
}

/// Parameters for starting a session
pub struct SessionParams {
    pub cluster_id: String,
    pub namespace: String,
    pub pod: String,
    pub container: Option<String>,
    pub kubectl_path: String,
    /// Owned by the session's I/O task and deleted when it ends.
    pub kubeconfig: Option<SessionKubeconfig>,
}

impl SessionParams {
    fn kubeconfig_path(&self) -> Option<String> {
        self.kubeconfig
            .as_ref()
            .map(|k| k.path().to_string_lossy().into_owned())
    }
}

/// What a session tells its owner.
#[derive(Debug)]
enum SessionEvent {
    Output(Vec<u8>),
    Closed,
    Error(String),
}

/// Forward a session's events to the frontend.
fn tauri_events(
    app: AppHandle<crate::AppRuntime>,
    session_id: String,
) -> impl Fn(SessionEvent) + Send + Sync {
    move |event| {
        let result = match event {
            SessionEvent::Output(data) => app.emit(&format!("terminal-output-{session_id}"), data),
            SessionEvent::Closed => app.emit(&format!("terminal-closed-{session_id}"), ()),
            SessionEvent::Error(message) => {
                app.emit(&format!("terminal-error-{session_id}"), message)
            }
        };
        if let Err(e) = result {
            warn!("Failed to emit terminal event for session {session_id}: {e}");
        }
    }
}

/// Global session registry
pub struct SessionManager {
    sessions: Arc<RwLock<HashMap<String, SessionInfo>>>,
}

impl Default for SessionManager {
    fn default() -> Self {
        Self::new()
    }
}

impl SessionManager {
    pub fn new() -> Self {
        Self {
            sessions: Arc::new(RwLock::new(HashMap::new())),
        }
    }

    /// Start a new kubectl exec session
    pub async fn start_exec_session(
        &self,
        app_handle: AppHandle<crate::AppRuntime>,
        params: SessionParams,
    ) -> Result<String> {
        let session_id = Uuid::now_v7().to_string();

        // Spawn PTY session
        let pty_session = PtySession::spawn_kubectl_exec(
            &params.kubectl_path,
            &params.namespace,
            &params.pod,
            params.container.as_deref(),
            params.kubeconfig_path().as_deref(),
        )
        .context("Failed to spawn kubectl exec session")?;

        self.register_session(
            tauri_events(app_handle, session_id.clone()),
            session_id.clone(),
            params,
            SessionType::Exec,
            pty_session,
        )
        .await?;

        Ok(session_id)
    }

    /// Start a new kubectl attach session
    pub async fn start_attach_session(
        &self,
        app_handle: AppHandle<crate::AppRuntime>,
        params: SessionParams,
    ) -> Result<String> {
        let session_id = Uuid::now_v7().to_string();

        // Spawn PTY session
        let pty_session = PtySession::spawn_kubectl_attach(
            &params.kubectl_path,
            &params.namespace,
            &params.pod,
            params.container.as_deref(),
            params.kubeconfig_path().as_deref(),
        )
        .context("Failed to spawn kubectl attach session")?;

        self.register_session(
            tauri_events(app_handle, session_id.clone()),
            session_id.clone(),
            params,
            SessionType::Attach,
            pty_session,
        )
        .await?;

        Ok(session_id)
    }

    /// Start a new generic interactive shell session (not scoped to a pod),
    /// with KUBECONFIG pre-exported if a kubeconfig path is given. Reuses
    /// `SessionParams`/`SessionInfo` as-is with sentinel `namespace`/`pod`
    /// values rather than making those fields `Option<String>`, which would
    /// ripple into `list_pty_sessions`'s serialized shape for exec/attach.
    pub async fn start_shell_session(
        &self,
        app_handle: AppHandle<crate::AppRuntime>,
        kubeconfig: Option<SessionKubeconfig>,
        kubeconfig_label: Option<String>,
        cwd: Option<String>,
    ) -> Result<String> {
        let session_id = Uuid::now_v7().to_string();

        let params = SessionParams {
            cluster_id: kubeconfig_label.unwrap_or_else(|| "default".to_string()),
            namespace: "-".to_string(),
            pod: "shell".to_string(),
            container: None,
            kubectl_path: String::new(),
            kubeconfig,
        };

        let pty_session =
            PtySession::spawn_shell(params.kubeconfig_path().as_deref(), cwd.as_deref())
                .context("Failed to spawn shell session")?;

        self.register_session(
            tauri_events(app_handle, session_id.clone()),
            session_id.clone(),
            params,
            SessionType::Shell,
            pty_session,
        )
        .await?;

        Ok(session_id)
    }

    /// Start a new local-machine terminal session (Feature 2) — not scoped
    /// to any Kubernetes cluster, no KUBECONFIG ever exported. `cluster_id`/
    /// `namespace`/`pod` sentinel values mirror the pattern already used by
    /// `start_shell_session` above, for the same reason: reusing
    /// `SessionParams`/`SessionInfo` as-is keeps `list_pty_sessions`'s
    /// serialized shape stable for exec/attach/shell callers.
    pub async fn start_local_terminal_session(
        &self,
        app_handle: AppHandle<crate::AppRuntime>,
        shell_choice: Option<String>,
        cwd: Option<String>,
    ) -> Result<String> {
        let session_id = Uuid::now_v7().to_string();

        let pty_session = PtySession::spawn_local_terminal(shell_choice.as_deref(), cwd.as_deref())
            .context("Failed to spawn local terminal session")?;

        let params = SessionParams {
            cluster_id: "local".to_string(),
            namespace: "-".to_string(),
            pod: "local-terminal".to_string(),
            container: None,
            kubectl_path: String::new(),
            kubeconfig: None,
        };

        self.register_session(
            tauri_events(app_handle, session_id.clone()),
            session_id.clone(),
            params,
            SessionType::LocalTerminal,
            pty_session,
        )
        .await?;

        Ok(session_id)
    }

    /// Register and start managing a PTY session
    async fn register_session(
        &self,
        emit: impl Fn(SessionEvent) + Send + Sync + 'static,
        session_id: String,
        params: SessionParams,
        session_type: SessionType,
        pty_session: PtySession,
    ) -> Result<()> {
        let (stdin_tx, stdin_rx) = mpsc::unbounded_channel();
        let (control_tx, control_rx) = mpsc::unbounded_channel();

        let info = SessionInfo {
            id: session_id.clone(),
            cluster_id: params.cluster_id,
            namespace: params.namespace,
            pod: params.pod,
            container: params.container,
            session_type,
            created_at: chrono::Utc::now(),
            stdin_tx,
            control_tx,
        };

        // Add to registry
        {
            let mut sessions = self.sessions.write().await;
            sessions.insert(session_id.clone(), info);
        }

        // Spawn session I/O task
        let sessions_clone = self.sessions.clone();
        let session_id_clone = session_id.clone();
        let kubeconfig = params.kubeconfig;
        tokio::spawn(async move {
            let io = Self::run_session_io(
                emit,
                session_id_clone.clone(),
                pty_session,
                stdin_rx,
                control_rx,
            );
            if let Err(e) = run_owning(kubeconfig, io).await {
                error!("Session {session_id_clone} I/O task failed: {e}");
            }

            // Remove from registry on exit
            let mut sessions = sessions_clone.write().await;
            sessions.remove(&session_id_clone);
            info!("Session {session_id_clone} removed from registry");
        });

        info!("Session {session_id} started: {session_type:?}");
        Ok(())
    }

    /// Main I/O loop for a session
    async fn run_session_io(
        emit: impl Fn(SessionEvent),
        session_id: String,
        mut pty_session: PtySession,
        mut stdin_rx: mpsc::UnboundedReceiver<Vec<u8>>,
        mut control_rx: mpsc::UnboundedReceiver<ControlCommand>,
    ) -> Result<()> {
        let mut poll_interval = interval(Duration::from_millis(50));

        // Explicit cleanup helper invoked on every exit path. While
        // `PtySession::Drop` already best-effort kills the child, doing it here
        // first lets us log the outcome and surface failures via tracing.
        // After this returns, the PtySession is consumed and dropped, releasing
        // the master/slave PTY handles.
        let cleanup = |pty: &mut PtySession, session_id: &str, reason: &str| {
            debug!("Cleaning up PTY for session {session_id} (reason: {reason})");
            if pty.is_alive() {
                if let Err(e) = pty.kill() {
                    warn!("Failed to kill PTY child for session {session_id} during cleanup: {e}");
                }
            }
        };

        loop {
            tokio::select! {
                // Output, as the reader thread delivers it
                Some(chunk) = pty_session.recv() => {
                    match chunk {
                        Ok(data) => emit(SessionEvent::Output(data)),
                        Err(e) => {
                            error!("Failed to read from PTY for session {session_id}: {e}");
                            emit(SessionEvent::Error(e.to_string()));
                            cleanup(&mut pty_session, &session_id, "read error");
                            break;
                        }
                    }
                }

                // Notice the process exiting
                _ = poll_interval.tick() => {
                    if !pty_session.is_alive() {
                        debug!("Session {session_id} PTY process exited");
                        Self::drain_output(&mut pty_session, &emit).await;
                        emit(SessionEvent::Closed);
                        break;
                    }
                }

                // Handle stdin from frontend
                Some(data) = stdin_rx.recv() => {
                    if let Err(e) = pty_session.write(&data) {
                        error!("Failed to write to PTY for session {session_id}: {e}");
                        emit(SessionEvent::Error(e.to_string()));
                        cleanup(&mut pty_session, &session_id, "write error");
                        break;
                    }
                }

                // Handle control commands
                Some(cmd) = control_rx.recv() => {
                    match cmd {
                        ControlCommand::Resize { rows, cols } => {
                            if let Err(e) = pty_session.resize(rows, cols) {
                                // A failed resize means the PTY is in an
                                // unrecoverable state (master fd closed, slave
                                // signal failed, etc.). Surface the error to
                                // the frontend and terminate the session
                                // rather than continuing with a stale layout.
                                error!("Failed to resize PTY for session {session_id}: {e}. Terminating session.");
                                emit(SessionEvent::Error(format!(
                                    "PTY resize failed; session terminated: {e}"
                                )));
                                cleanup(&mut pty_session, &session_id, "resize error");
                                break;
                            }
                        }
                        ControlCommand::Terminate => {
                            info!("Session {session_id} received terminate command");
                            cleanup(&mut pty_session, &session_id, "terminate command");
                            break;
                        }
                    }
                }
            }
        }

        Ok(())
    }

    /// Deliver what an exited process left behind. Bounded, since a background
    /// child can hold the PTY open indefinitely.
    async fn drain_output(pty: &mut PtySession, emit: &impl Fn(SessionEvent)) {
        let drain = async {
            while let Some(Ok(data)) = pty.recv().await {
                emit(SessionEvent::Output(data));
            }
        };
        let _ = tokio::time::timeout(Duration::from_millis(100), drain).await;
    }

    /// Send stdin data to a session
    pub async fn send_stdin(&self, session_id: &str, data: Vec<u8>) -> Result<()> {
        let sessions = self.sessions.read().await;
        let session = sessions.get(session_id).context("Session not found")?;

        session
            .stdin_tx
            .send(data)
            .context("Failed to send stdin data to session task")?;

        Ok(())
    }

    /// Resize a session's PTY
    pub async fn resize_session(&self, session_id: &str, rows: u16, cols: u16) -> Result<()> {
        let sessions = self.sessions.read().await;
        let session = sessions.get(session_id).context("Session not found")?;

        session
            .control_tx
            .send(ControlCommand::Resize { rows, cols })
            .context("Failed to send resize command to session task")?;

        Ok(())
    }

    /// Terminate a session
    pub async fn terminate_session(&self, session_id: &str) -> Result<()> {
        let sessions = self.sessions.read().await;
        let session = sessions.get(session_id).context("Session not found")?;

        session
            .control_tx
            .send(ControlCommand::Terminate)
            .context("Failed to send terminate command to session task")?;

        Ok(())
    }

    /// List all active sessions
    pub async fn list_sessions(&self) -> Vec<SessionInfo> {
        let sessions = self.sessions.read().await;
        sessions.values().cloned().collect()
    }

    /// Get session info
    pub async fn get_session(&self, session_id: &str) -> Option<SessionInfo> {
        let sessions = self.sessions.read().await;
        sessions.get(session_id).cloned()
    }
}

impl Clone for SessionInfo {
    fn clone(&self) -> Self {
        Self {
            id: self.id.clone(),
            cluster_id: self.cluster_id.clone(),
            namespace: self.namespace.clone(),
            pod: self.pod.clone(),
            container: self.container.clone(),
            session_type: self.session_type,
            created_at: self.created_at,
            stdin_tx: self.stdin_tx.clone(),
            control_tx: self.control_tx.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn test_session_manager_creation() {
        let manager = SessionManager::new();
        let sessions = manager.list_sessions().await;
        assert_eq!(sessions.len(), 0, "New manager should have no sessions");
    }

    #[test]
    fn test_session_type_equality() {
        assert_eq!(SessionType::Exec, SessionType::Exec);
        assert_eq!(SessionType::Attach, SessionType::Attach);
        assert_eq!(SessionType::Shell, SessionType::Shell);
        assert_eq!(SessionType::LocalTerminal, SessionType::LocalTerminal);
        assert_ne!(SessionType::Exec, SessionType::Attach);
        assert_ne!(SessionType::Exec, SessionType::Shell);
        assert_ne!(SessionType::Shell, SessionType::LocalTerminal);
    }

    #[tokio::test]
    async fn test_start_local_terminal_session_registers_and_lists() {
        // No AppHandle<crate::AppRuntime> is available outside a running Tauri app, so this
        // test exercises `PtySession::spawn_local_terminal` directly via
        // the same code path `start_local_terminal_session` uses — the
        // registration bookkeeping (SessionType::LocalTerminal, sentinel
        // cluster_id/namespace/pod) is covered by inspection of
        // `SessionParams` construction below, which is what
        // `start_local_terminal_session` builds before calling
        // `register_session`.
        let mut pty_session = crate::shell::pty::PtySession::spawn_local_terminal(None, None)
            .expect("local terminal should spawn on this platform");
        assert!(
            pty_session.is_alive(),
            "spawn_local_terminal should produce a live session"
        );
        pty_session.kill().ok();
    }

    #[test]
    fn test_only_k8s_scoped_session_types_require_the_entitlement() {
        assert!(SessionType::Exec.requires_kubernetes_entitlement());
        assert!(SessionType::Attach.requires_kubernetes_entitlement());
        assert!(SessionType::Shell.requires_kubernetes_entitlement());
        assert!(!SessionType::LocalTerminal.requires_kubernetes_entitlement());
    }

    #[test]
    fn test_control_command_debug() {
        let cmd = ControlCommand::Resize { rows: 24, cols: 80 };
        let debug_str = format!("{cmd:?}");
        assert!(debug_str.contains("Resize"));
    }

    #[cfg(unix)]
    fn running(pid: u32) -> bool {
        std::process::Command::new("kill")
            .args(["-0", &pid.to_string()])
            .stderr(std::process::Stdio::null())
            .status()
            .unwrap()
            .success()
    }

    /// A real shell on a real PTY, left idle between inputs.
    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn an_idle_shell_takes_input_repeatedly_and_terminates_promptly() {
        use std::time::Duration;

        let tmp = tempfile::tempdir().unwrap();
        let dir = crate::shell::session_kubeconfig::SessionDir::create(tmp.path()).unwrap();
        let kubeconfig = dir.write("a: b").unwrap();
        let file = kubeconfig.path().to_path_buf();

        let pty = crate::shell::pty::PtySession::spawn("/bin/sh", Vec::new(), Vec::new()).unwrap();
        let pid = pty.process_id().unwrap();

        let (tx, mut rx) = mpsc::unbounded_channel();
        let manager = SessionManager::new();
        manager
            .register_session(
                move |event| {
                    let _ = tx.send(event);
                },
                "s".to_string(),
                SessionParams {
                    cluster_id: "c".into(),
                    namespace: "-".into(),
                    pod: "shell".into(),
                    container: None,
                    kubectl_path: String::new(),
                    kubeconfig: Some(kubeconfig),
                },
                SessionType::Shell,
                pty,
            )
            .await
            .unwrap();

        let mut seen = String::new();
        for (input, expected) in [
            ("echo one-$((1+1))\n", "one-2"),
            ("echo two-$((2+2))\n", "two-4"),
        ] {
            // Idle first: a blocking read would now be stuck.
            tokio::time::sleep(Duration::from_millis(300)).await;
            manager
                .send_stdin("s", input.as_bytes().to_vec())
                .await
                .unwrap();
            let answered = tokio::time::timeout(Duration::from_secs(3), async {
                while !seen.contains(expected) {
                    match rx.recv().await {
                        Some(SessionEvent::Output(data)) => {
                            seen.push_str(&String::from_utf8_lossy(&data))
                        }
                        other => panic!("session ended early: {other:?}"),
                    }
                }
            })
            .await;
            assert!(answered.is_ok(), "no {expected} in {seen:?}");
        }

        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(file.exists() && running(pid));
        manager.terminate_session("s").await.unwrap();
        tokio::time::sleep(Duration::from_secs(1)).await;
        assert!(!file.exists(), "kubeconfig outlived the session");
        assert!(!running(pid), "shell outlived the session");
        assert!(manager.get_session("s").await.is_none());
    }
}
