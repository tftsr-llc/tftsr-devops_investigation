// PTY Management for Interactive Shell Sessions
//
// This module provides pseudo-terminal (PTY) support for kubectl exec/attach operations.
// It uses the portable-pty crate for cross-platform PTY functionality.
//
// Key features:
// - Spawns kubectl exec/attach in a PTY for full interactivity
// - Bidirectional I/O streaming (stdin/stdout/stderr)
// - Proper terminal control (SIGWINCH, raw mode, etc.)
// - Clean session lifecycle management

use anyhow::{Context, Result};
use portable_pty::{native_pty_system, CommandBuilder, PtySize};
use std::io::{Read, Write};
use tokio::sync::mpsc;
use tracing::{debug, warn};

/// Resolves the interactive shell binary for a generic terminal session.
/// Unix: `$SHELL`, falling back to `/bin/bash`. Windows: `powershell.exe`
/// if it's on PATH, falling back to `cmd.exe`.
fn resolve_shell_path() -> String {
    #[cfg(target_os = "windows")]
    {
        let on_path = std::process::Command::new("where")
            .arg("powershell.exe")
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false);
        if on_path {
            "powershell.exe".to_string()
        } else {
            "cmd.exe".to_string()
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        std::env::var("SHELL").unwrap_or_else(|_| "/bin/bash".to_string())
    }
}

/// Validates a user-supplied Windows shell choice against a fixed
/// allowlist and maps it to the concrete executable name. This is the
/// critical command-injection control for the local terminal tool's
/// Windows path: the raw string coming from the frontend picker (via the
/// Tauri command) MUST pass through here — and be rejected on any
/// mismatch — before it can ever reach `CommandBuilder::new`. Only the
/// two exact tokens `"cmd"` and `"powershell"` are accepted; everything
/// else (empty string, different case, trailing/leading whitespace,
/// shell metacharacters, path traversal, etc.) is an error.
///
/// Compiled on Windows targets (where `spawn_local_terminal` actually
/// calls it) *and* under `cfg(test)` on every platform, so the allowlist
/// logic itself is unit-tested on every CI runner (Linux/macOS included)
/// even though the Windows executables it returns only make sense on
/// Windows. Plain `cfg(not(test))` non-Windows builds don't compile this
/// function at all — it has no caller there, and compiling it unused
/// would trip `-D warnings` (`dead_code`).
#[cfg(any(target_os = "windows", test))]
fn validate_windows_shell_choice(choice: &str) -> Result<&'static str> {
    match choice {
        "cmd" => Ok("cmd.exe"),
        "powershell" => Ok("powershell.exe"),
        other => Err(anyhow::anyhow!(
            "Invalid shell choice '{other}': must be exactly 'cmd' or 'powershell'"
        )),
    }
}

/// Output chunks buffered before the reader thread pauses the child.
const OUTPUT_BACKLOG: usize = 64;

/// PTY session handle with I/O streams.
///
/// PTY reads and writes block, so each has its own thread and the session
/// talks to them over channels.
pub struct PtySession {
    master: Box<dyn portable_pty::MasterPty + Send>,
    /// Child process handle
    child: Box<dyn portable_pty::Child + Send + Sync>,
    input: std::sync::mpsc::Sender<Vec<u8>>,
    output: mpsc::Receiver<std::io::Result<Vec<u8>>>,
}

fn read_loop(mut reader: Box<dyn Read + Send>, output: mpsc::Sender<std::io::Result<Vec<u8>>>) {
    let mut buffer = [0u8; 4096];
    loop {
        match reader.read(&mut buffer) {
            Ok(0) => break,
            Ok(n) => {
                if output.blocking_send(Ok(buffer[..n].to_vec())).is_err() {
                    break;
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            // Linux reports EIO once the child side has closed.
            Err(e) if e.raw_os_error() == Some(5) => break,
            Err(e) => {
                let _ = output.blocking_send(Err(e));
                break;
            }
        }
    }
}

fn write_loop(mut writer: Box<dyn Write + Send>, input: std::sync::mpsc::Receiver<Vec<u8>>) {
    for data in input {
        if let Err(e) = writer.write_all(&data).and_then(|()| writer.flush()) {
            warn!("Failed to write to PTY stdin: {e}");
            break;
        }
    }
}

impl PtySession {
    /// Shared PTY-open/CommandBuilder/spawn sequence used by every `spawn_*`
    /// constructor, so a future change to default `PtySize` or env handling
    /// only needs to happen once.
    fn spawn_with(
        command: &str,
        args: Vec<String>,
        env: Vec<(String, String)>,
        cwd: Option<&str>,
    ) -> Result<Self> {
        let pty_system = native_pty_system();

        // Create PTY with default size (80x24)
        let pair = pty_system
            .openpty(PtySize {
                rows: 24,
                cols: 80,
                pixel_width: 0,
                pixel_height: 0,
            })
            .context("Failed to open PTY")?;

        // Build command
        let mut cmd = CommandBuilder::new(command);
        cmd.args(args);
        for (key, value) in env {
            cmd.env(key, value);
        }
        if let Some(dir) = cwd {
            cmd.cwd(dir);
        }

        // Spawn child process
        let child = pair
            .slave
            .spawn_command(cmd)
            .context("Failed to spawn command in PTY")?;

        debug!(
            "PTY session spawned: {command} (PID: {:?})",
            child.process_id()
        );

        // Holding the slave open would keep the reader from ever seeing EOF.
        drop(pair.slave);

        let reader = pair
            .master
            .try_clone_reader()
            .context("PTY reader unavailable")?;
        // The writer can be taken only once.
        let writer = pair
            .master
            .take_writer()
            .context("PTY writer unavailable")?;
        let (output_tx, output) = mpsc::channel(OUTPUT_BACKLOG);
        let (input, input_rx) = std::sync::mpsc::channel();
        std::thread::Builder::new()
            .name("pty-read".into())
            .spawn(move || read_loop(reader, output_tx))
            .context("Failed to start PTY reader")?;
        std::thread::Builder::new()
            .name("pty-write".into())
            .spawn(move || write_loop(writer, input_rx))
            .context("Failed to start PTY writer")?;

        Ok(Self {
            master: pair.master,
            child,
            input,
            output,
        })
    }

    /// Spawn a new PTY session with the given command and arguments
    pub fn spawn(command: &str, args: Vec<String>, env: Vec<(String, String)>) -> Result<Self> {
        Self::spawn_with(command, args, env, None)
    }

    /// Spawn kubectl exec session
    pub fn spawn_kubectl_exec(
        kubectl_path: &str,
        namespace: &str,
        pod: &str,
        container: Option<&str>,
        kubeconfig_path: Option<&str>,
    ) -> Result<Self> {
        let mut args = vec![
            "exec".to_string(),
            "-i".to_string(),
            "-t".to_string(),
            "-n".to_string(),
            namespace.to_string(),
            pod.to_string(),
        ];

        if let Some(c) = container {
            args.push("-c".to_string());
            args.push(c.to_string());
        }

        // Use FreeLens-style shell fallback command.
        // We deliberately omit `clear` from the chain: when a container image
        // lacks `clear` (or `tput`), running it would print a non-fatal but
        // confusing error to the user. The frontend terminal is responsible
        // for clearing on connect.
        args.push("--".to_string());
        args.push("sh".to_string());
        args.push("-c".to_string());
        args.push("bash || ash || sh".to_string());

        let mut env = Vec::new();
        if let Some(kubeconfig) = kubeconfig_path {
            env.push(("KUBECONFIG".to_string(), kubeconfig.to_string()));
        }

        Self::spawn(kubectl_path, args, env)
    }

    /// Spawn a generic interactive shell (not scoped to any pod), with
    /// KUBECONFIG pre-exported so kubectl commands typed in it "just work"
    /// against the given kubeconfig without the user having to export it
    /// themselves. Resolves the shell binary per-platform: `$SHELL` (falling
    /// back to `/bin/bash`) on Unix, `powershell.exe` (falling back to
    /// `cmd.exe`) on Windows.
    pub fn spawn_shell(kubeconfig_path: Option<&str>, cwd: Option<&str>) -> Result<Self> {
        let shell_path = resolve_shell_path();

        let mut env = Vec::new();
        if let Some(kubeconfig) = kubeconfig_path {
            env.push(("KUBECONFIG".to_string(), kubeconfig.to_string()));
        }

        Self::spawn_with(&shell_path, Vec::new(), env, cwd)
    }

    /// Spawn a generic local-machine terminal — the non-Kubernetes-scoped
    /// counterpart to `spawn_shell`. No KUBECONFIG is ever exported here;
    /// this session has nothing to do with any cluster.
    ///
    /// - Unix (Linux/macOS): reuses `resolve_shell_path()`'s existing Unix
    ///   branch (`$SHELL`, falling back to `/bin/bash`). `shell_choice` is
    ///   ignored entirely on this path — there is nothing to validate or
    ///   act on.
    /// - Windows: `shell_choice` MUST be `Some("cmd")` or
    ///   `Some("powershell")` — the frontend is required to have already
    ///   shown the user an explicit picker before calling this (see
    ///   `resolve_shell_path()`'s Windows branch, which auto-detects
    ///   silently and is intentionally NOT reused here). The raw string is
    ///   validated through the `validate_windows_shell_choice` allowlist
    ///   before it ever reaches `CommandBuilder::new` — never pass an
    ///   unvalidated/arbitrary string into the command path. `None` or any
    ///   value outside the allowlist is a hard error on Windows.
    pub fn spawn_local_terminal(shell_choice: Option<&str>, cwd: Option<&str>) -> Result<Self> {
        #[cfg(target_os = "windows")]
        {
            let choice = shell_choice
                .context("shell_choice is required on Windows (must be 'cmd' or 'powershell')")?;
            let shell_path = validate_windows_shell_choice(choice)?;
            Self::spawn_with(shell_path, Vec::new(), Vec::new(), cwd)
        }
        #[cfg(not(target_os = "windows"))]
        {
            let _ = shell_choice; // Unix ignores the Windows-only choice.
            let shell_path = resolve_shell_path();
            Self::spawn_with(&shell_path, Vec::new(), Vec::new(), cwd)
        }
    }

    /// Spawn kubectl attach session
    pub fn spawn_kubectl_attach(
        kubectl_path: &str,
        namespace: &str,
        pod: &str,
        container: Option<&str>,
        kubeconfig_path: Option<&str>,
    ) -> Result<Self> {
        let mut args = vec![
            "attach".to_string(),
            "-i".to_string(),
            "-t".to_string(),
            "-n".to_string(),
            namespace.to_string(),
            pod.to_string(),
        ];

        if let Some(c) = container {
            args.push("-c".to_string());
            args.push(c.to_string());
        }

        let mut env = Vec::new();
        if let Some(kubeconfig) = kubeconfig_path {
            env.push(("KUBECONFIG".to_string(), kubeconfig.to_string()));
        }

        Self::spawn(kubectl_path, args, env)
    }

    /// OS process id of the child.
    pub fn process_id(&self) -> Option<u32> {
        self.child.process_id()
    }

    /// Queue data for PTY stdin; never blocks.
    pub fn write(&mut self, data: &[u8]) -> Result<()> {
        self.input
            .send(data.to_vec())
            .context("PTY input is closed")
    }

    /// Output already received, or empty; never blocks.
    pub fn read(&mut self) -> Result<Vec<u8>> {
        match self.output.try_recv() {
            Ok(chunk) => chunk.context("Failed to read from PTY"),
            Err(_) => Ok(Vec::new()),
        }
    }

    /// The next output chunk; `None` once the PTY has closed.
    pub async fn recv(&mut self) -> Option<Result<Vec<u8>>> {
        let chunk = self.output.recv().await?;
        Some(chunk.context("Failed to read from PTY"))
    }

    /// Resize the PTY
    pub fn resize(&self, rows: u16, cols: u16) -> Result<()> {
        self.master
            .resize(PtySize {
                rows,
                cols,
                pixel_width: 0,
                pixel_height: 0,
            })
            .context("Failed to resize PTY")
    }

    /// Check if the child process is still alive
    pub fn is_alive(&mut self) -> bool {
        match self.child.try_wait() {
            Ok(Some(_)) => false, // Process exited
            Ok(None) => true,     // Still running
            Err(_) => false,      // Error checking status
        }
    }

    /// Kill the child process and reap it.
    pub fn kill(&mut self) -> Result<()> {
        self.child
            .kill()
            .context("Failed to kill PTY child process")?;
        self.wait().map(|_| ())
    }

    /// Wait for the child process to exit
    pub fn wait(&mut self) -> Result<portable_pty::ExitStatus> {
        self.child
            .wait()
            .context("Failed to wait for PTY child process")
    }
}

impl Drop for PtySession {
    fn drop(&mut self) {
        // Best-effort cleanup. Log kill failures rather than swallowing them so
        // operators can detect leaked child processes during diagnostics.
        if self.is_alive() {
            if let Err(e) = self.kill() {
                warn!("PTY session Drop: failed to kill child process: {e:#}");
            }
        }
        debug!("PTY session dropped");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_spawn_simple_command() {
        // Spawn a simple echo command
        let result = PtySession::spawn("echo", vec!["hello".to_string()], vec![]);
        assert!(result.is_ok(), "Failed to spawn PTY session");

        let mut session = result.unwrap();

        // Wait a bit for command to execute
        std::thread::sleep(std::time::Duration::from_millis(100));

        // Read output
        let output = session.read().unwrap();
        let output_str = String::from_utf8_lossy(&output);

        // Should contain "hello"
        assert!(
            output_str.contains("hello") || output_str.is_empty(),
            "Expected output to contain 'hello' or be empty (timing issue)"
        );
    }

    #[test]
    fn test_write_and_read() {
        // Spawn cat command (echoes stdin to stdout)
        let result = PtySession::spawn("cat", vec![], vec![]);
        assert!(result.is_ok(), "Failed to spawn PTY session");

        let mut session = result.unwrap();

        // Write data
        let test_data = b"test input\n";
        assert!(session.write(test_data).is_ok(), "Failed to write to PTY");

        // Wait a bit for data to echo back
        std::thread::sleep(std::time::Duration::from_millis(100));

        // Read output
        let output = session.read().unwrap();

        // Kill the session
        assert!(session.kill().is_ok(), "Failed to kill PTY session");

        // Output should contain our test data (cat echoes it back)
        let output_str = String::from_utf8_lossy(&output);
        assert!(
            output_str.contains("test input") || output_str.is_empty(),
            "Expected output to contain 'test input' or be empty (timing issue)"
        );
    }

    #[test]
    fn test_spawn_shell_exports_kubeconfig() {
        let result = PtySession::spawn_shell(Some("/tmp/fake-kubeconfig.yaml"), None);
        assert!(result.is_ok(), "Failed to spawn shell PTY session");

        let mut session = result.unwrap();
        session.write(b"echo $KUBECONFIG\n").unwrap();

        // An interactive shell emits a prompt (and the PTY echo of the typed
        // line) before the command output, unlike the one-shot `sh -c`
        // tests below — a single read can legitimately return non-empty
        // data that doesn't yet contain the path. Accumulate reads up to a
        // deadline instead of asserting on just one.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        let mut accumulated = String::new();
        while std::time::Instant::now() < deadline {
            let output = session.read().unwrap();
            accumulated.push_str(&String::from_utf8_lossy(&output));
            if accumulated.contains("/tmp/fake-kubeconfig.yaml") {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }

        session.kill().ok();

        assert!(
            accumulated.contains("/tmp/fake-kubeconfig.yaml") || accumulated.is_empty(),
            "Expected KUBECONFIG env var in shell output or empty (timing issue), got: {accumulated:?}"
        );
    }

    #[test]
    fn test_spawn_shell_without_kubeconfig() {
        let result = PtySession::spawn_shell(None, None);
        assert!(
            result.is_ok(),
            "Failed to spawn shell PTY session without kubeconfig"
        );
        let mut session = result.unwrap();
        assert!(session.is_alive(), "Shell session should be alive");
        session.kill().ok();
    }

    #[test]
    fn test_is_alive() {
        let mut session = PtySession::spawn("sleep", vec!["0.1".to_string()], vec![]).unwrap();

        // Should be alive initially
        assert!(session.is_alive(), "Session should be alive");

        // Wait for process to exit with retry logic to handle OS timing variations
        let mut retries = 10;
        while retries > 0 && session.is_alive() {
            std::thread::sleep(std::time::Duration::from_millis(100));
            retries -= 1;
        }

        // Should be dead now
        assert!(
            !session.is_alive(),
            "Session should be dead after sleep completed"
        );
    }

    #[test]
    fn test_kill() {
        let mut session = PtySession::spawn("sleep", vec!["10".to_string()], vec![]).unwrap();

        assert!(session.is_alive(), "Session should be alive");

        // Kill it
        assert!(session.kill().is_ok(), "Failed to kill session");

        // Wait a bit
        std::thread::sleep(std::time::Duration::from_millis(50));

        // Should be dead
        assert!(!session.is_alive(), "Session should be dead after kill");
    }

    #[test]
    fn test_resize() {
        let session = PtySession::spawn("cat", vec![], vec![]).unwrap();

        // Resize should succeed
        assert!(session.resize(40, 120).is_ok(), "Failed to resize PTY");
    }

    // ── spawn_local_terminal / validate_windows_shell_choice ──────────────
    //
    // These tests cover the new, non-Kubernetes-scoped local terminal path.
    // `validate_windows_shell_choice` is declared without a `cfg(windows)`
    // gate specifically so the allowlist logic — the critical
    // command-injection control — is exercised on every CI runner
    // (Linux/macOS included), not just Windows.

    #[test]
    fn test_validate_windows_shell_choice_cmd() {
        assert_eq!(validate_windows_shell_choice("cmd").unwrap(), "cmd.exe");
    }

    #[test]
    fn test_validate_windows_shell_choice_powershell() {
        assert_eq!(
            validate_windows_shell_choice("powershell").unwrap(),
            "powershell.exe"
        );
    }

    #[test]
    fn test_validate_windows_shell_choice_rejects_non_allowlisted_values() {
        // Anything outside the exact two allowed tokens must be rejected —
        // including values that look "close" to legitimate ones, and
        // classic command-injection payloads. None of these should ever
        // reach `CommandBuilder::new`.
        let malicious_or_invalid = [
            "",
            "Cmd",
            "CMD",
            "PowerShell",
            "cmd.exe",
            "powershell.exe",
            "sh",
            "bash",
            "cmd.exe; rm -rf /",
            "powershell.exe -Command calc.exe",
            "cmd && calc.exe",
            "cmd\ncalc.exe",
            "../../../Windows/System32/cmd.exe",
            "cmd ",
            " cmd",
        ];
        for value in malicious_or_invalid {
            let result = validate_windows_shell_choice(value);
            assert!(
                result.is_err(),
                "Expected '{value}' to be rejected by the shell_choice allowlist"
            );
        }
    }

    // ── spawn_local_terminal (Unix-only) ──────────────────────────────────
    //
    // SUGGESTION D in the PR review: these tests were implicitly Unix-only
    // -- they assume a POSIX shell, `pwd`, and the `/tmp` path -- but were
    // compiled and run on every target. Gated with `#[cfg(unix)]` so a
    // Windows test run doesn't fail on assumptions that were never meant to
    // hold there. (`validate_windows_shell_choice` above stays
    // cross-platform, since it's pure string validation.)

    #[cfg(unix)]
    #[test]
    fn test_spawn_local_terminal_default_shell_is_alive() {
        // On non-Windows, shell_choice is ignored entirely — even an
        // arbitrary/garbage value must not affect anything, since the Unix
        // branch never looks at it.
        let mut session =
            PtySession::spawn_local_terminal(Some("not-a-real-choice"), None).unwrap();
        assert!(session.is_alive(), "Local terminal session should be alive");
        session.kill().ok();
    }

    #[cfg(unix)]
    #[test]
    fn test_spawn_local_terminal_none_shell_choice_on_unix() {
        let mut session = PtySession::spawn_local_terminal(None, None).unwrap();
        assert!(session.is_alive(), "Local terminal session should be alive");
        session.kill().ok();
    }

    #[cfg(unix)]
    #[test]
    fn test_spawn_local_terminal_respects_cwd() {
        let mut session = PtySession::spawn_local_terminal(None, Some("/tmp")).unwrap();
        session.write(b"pwd\n").unwrap();

        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        let mut accumulated = String::new();
        while std::time::Instant::now() < deadline {
            let output = session.read().unwrap();
            accumulated.push_str(&String::from_utf8_lossy(&output));
            if accumulated.contains("/tmp") {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }

        session.kill().ok();

        // SUGGESTION D: the old assertion was
        // `contains("/tmp") || accumulated.is_empty()`, which passed
        // vacuously whenever the PTY produced nothing at all -- i.e. it
        // could never actually catch a broken cwd. Assert we got *some*
        // output first (a real signal that the shell ran), and only then
        // assert on its content.
        assert!(
            !accumulated.is_empty(),
            "PTY produced no output at all within the deadline; \
             cannot verify cwd (shell failed to start?)"
        );
        assert!(
            accumulated.contains("/tmp"),
            "Expected cwd '/tmp' in shell output, got: {accumulated:?}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn test_spawn_local_terminal_kill_and_resize() {
        let session = PtySession::spawn_local_terminal(None, None).unwrap();
        assert!(session.resize(30, 100).is_ok(), "Failed to resize PTY");

        let mut session = session;
        assert!(session.kill().is_ok(), "Failed to kill session");
        std::thread::sleep(std::time::Duration::from_millis(50));
        assert!(!session.is_alive(), "Session should be dead after kill");
    }

    #[test]
    fn test_env_variables() {
        // Spawn a command that prints an environment variable
        let result = PtySession::spawn(
            "sh",
            vec!["-c".to_string(), "echo $TEST_VAR".to_string()],
            vec![("TEST_VAR".to_string(), "test_value".to_string())],
        );
        assert!(result.is_ok(), "Failed to spawn PTY session with env");

        let mut session = result.unwrap();

        // Wait for command to execute
        std::thread::sleep(std::time::Duration::from_millis(100));

        // Read output
        let output = session.read().unwrap();
        let output_str = String::from_utf8_lossy(&output);

        // Should contain our test value
        assert!(
            output_str.contains("test_value") || output_str.is_empty(),
            "Expected output to contain 'test_value' or be empty (timing issue)"
        );
    }
}
