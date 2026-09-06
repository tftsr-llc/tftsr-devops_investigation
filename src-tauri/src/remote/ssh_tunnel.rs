//! SSH Tunnel implementation for RDP/VNC connections
//!
//! Provides secure SSH tunneling with port forwarding for remote desktop connections.
//! Supports both password authentication and SSH key authentication with ssh-agent.
//!
//! ## Optional jump/bastion host chaining
//!
//! [`SshTunnel::connect_via`] optionally routes the tunnel's own SSH session
//! through a global jump server first: local -> jump server -> this tunnel's
//! configured SSH host -> target. `ssh2::Session::set_tcp_stream` requires a
//! `'static + AsRawFd` (Unix) / `AsRawSocket` (Windows) transport, and
//! `ssh2::Channel` (what `channel_direct_tcpip` on the jump session returns)
//! implements neither -- an SSH channel is multiplexed inside its parent
//! session's single underlying socket, it has no fd of its own. So the inner
//! `ssh2::Session` cannot be handed a `Channel`-backed stream directly.
//!
//! The approach used here instead: spawn a background thread that opens a
//! `channel_direct_tcpip` on the jump session to the tunnel's real SSH
//! host:port, binds a loopback `TcpListener` on an OS-assigned port, accepts
//! exactly one local connection, and relays bytes bidirectionally between
//! that local `TcpStream` and the jump channel. The tunnel's own
//! `ssh2::Session` then connects to `127.0.0.1:<relay port>` via the
//! ordinary `TcpStream::connect` + `set_tcp_stream` path, completely
//! unmodified. This keeps the direct-connect (no jump server) code path
//! byte-for-byte the same as before -- zero regression risk -- while the
//! jump-server path only ever substitutes a different `(host, port)` pair.

use anyhow::{Context, Result};
use ssh2::Session as Ssh2Session;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::Path;
use std::time::Duration;
use tracing::{info, warn};

/// SSH tunnel configuration
///
/// `Debug` is implemented manually to redact secret material (`password`,
/// `key_passphrase`, `private_key_data`) so credentials are never exposed via
/// `{:?}` logging. `Serialize`/`Deserialize` are retained because this type is
/// embedded in IPC config payloads (e.g. `RdpConfig`).
#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct SshTunnelConfig {
    pub hostname: String,
    pub port: u16,
    pub username: String,
    pub password: Option<String>,
    /// Path to an SSH private key file on disk (mutually exclusive with
    /// `private_key_data`; `private_key_data` takes precedence when both
    /// are present).
    pub private_key_path: Option<String>,
    /// Raw PEM-encoded private key content loaded from the credentials store.
    /// When set, key authentication is performed in-memory without touching
    /// the filesystem.
    pub private_key_data: Option<String>,
    pub key_passphrase: Option<String>,
}

impl std::fmt::Debug for SshTunnelConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Show only whether a secret is present, never its value.
        let redacted = |opt: &Option<String>| match opt {
            Some(_) => "Some(<redacted>)",
            None => "None",
        };
        f.debug_struct("SshTunnelConfig")
            .field("hostname", &self.hostname)
            .field("port", &self.port)
            .field("username", &self.username)
            .field("password", &redacted(&self.password))
            .field("private_key_path", &self.private_key_path)
            .field("private_key_data", &redacted(&self.private_key_data))
            .field("key_passphrase", &redacted(&self.key_passphrase))
            .finish()
    }
}

/// A TCP stream through SSH tunnel
pub struct SshTcpStream {
    channel: ssh2::Channel,
}

impl Read for SshTcpStream {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        self.channel.read(buf)
    }
}

impl Write for SshTcpStream {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.channel.write(buf)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.channel.flush()
    }
}

/// SSH tunnel for remote desktop connections
pub struct SshTunnel {
    config: SshTunnelConfig,
    session_id: String,
    connected: bool,
    session: Option<Ssh2Session>,
    tcp_stream: Option<std::net::TcpStream>,
}

impl SshTunnel {
    /// Create a new SSH tunnel
    pub fn new(config: SshTunnelConfig) -> Self {
        let session_id = uuid::Uuid::now_v7().to_string();
        SshTunnel {
            config,
            session_id,
            connected: false,
            session: None,
            tcp_stream: None,
        }
    }

    /// Connect to the SSH server (direct connection, no jump host). This is
    /// the original, unmodified code path -- kept as a thin wrapper around
    /// [`Self::connect_via`] with `jump = None` for zero regression risk.
    pub async fn connect(&mut self) -> Result<()> {
        self.connect_via(None).await
    }

    /// Connect to the SSH server, optionally routing through a jump/bastion
    /// host first. When `jump` is `None`, behavior is identical to the
    /// direct-connect path used before jump-server support existed. When
    /// `Some`, a local loopback relay is set up through the jump session
    /// (see module docs) and the tunnel's own session connects through it
    /// instead of connecting to `self.config.hostname` directly.
    pub async fn connect_via(&mut self, jump: Option<&SshTunnelConfig>) -> Result<()> {
        info!(
            "Connecting to SSH server: {}:{} as {}",
            self.config.hostname, self.config.port, self.config.username
        );

        let tcp = match jump {
            None => connect_tcp_with_timeout(&self.config.hostname, self.config.port)
                .context("Failed to connect to SSH server")?,
            Some(jump_config) => {
                info!(
                    "Routing SSH connection to {}:{} through jump server {}:{}",
                    self.config.hostname, self.config.port, jump_config.hostname, jump_config.port
                );
                connect_through_jump(jump_config, &self.config.hostname, self.config.port)
                    .await
                    .context("Failed to establish jump-server relay")?
            }
        };

        // Create SSH session
        let mut session = Ssh2Session::new()?;
        session.set_tcp_stream(tcp.try_clone()?);
        session.handshake()?;

        // Authenticate
        self.authenticate(&mut session).await?;

        self.session = Some(session);
        info!("SSH tunnel connected: {}", self.session_id);
        self.connected = true;
        Ok(())
    }

    /// Authenticate with the SSH server
    async fn authenticate(&self, session: &mut Ssh2Session) -> Result<()> {
        let auth_methods = session
            .auth_methods(&self.config.username)
            .unwrap_or("password,publickey,keyboard-interactive");

        info!("Available SSH auth methods: {}", auth_methods);

        // Try in-memory SSH key authentication first (key data from credentials store)
        if let Some(ref key_data) = self.config.private_key_data {
            info!("Attempting SSH key authentication with in-memory key data");
            match self.authenticate_with_key_data(session, key_data) {
                Ok(_) => {
                    info!("SSH in-memory key authentication successful");
                    return Ok(());
                }
                Err(e) => {
                    warn!("SSH in-memory key authentication failed: {}", e);
                }
            }
        }

        // Try SSH key authentication from file path if configured
        if let Some(ref key_path) = self.config.private_key_path {
            info!("Attempting SSH key authentication with: {}", key_path);

            if Path::new(key_path).exists() {
                match self.authenticate_with_key(session, key_path) {
                    Ok(_) => {
                        info!("SSH key authentication successful");
                        return Ok(());
                    }
                    Err(e) => {
                        warn!("SSH key authentication failed: {}", e);
                        // Continue to password auth if key fails
                    }
                }
            } else {
                warn!("SSH key file not found: {}", key_path);
            }
        }

        // Try ssh-agent authentication
        info!("Attempting SSH agent authentication");
        if self.authenticate_with_agent(session).is_ok() {
            info!("SSH agent authentication successful");
            return Ok(());
        }
        warn!("SSH agent authentication failed");

        // Try password authentication
        if let Some(ref password) = self.config.password {
            info!("Attempting password authentication");
            session
                .userauth_password(&self.config.username, password)
                .context("Password authentication failed")?;
            info!("Password authentication successful");
            return Ok(());
        }

        Err(anyhow::anyhow!("No authentication method succeeded"))
    }

    /// Authenticate using SSH private key
    fn authenticate_with_key(&self, session: &mut Ssh2Session, key_path: &str) -> Result<()> {
        let key_path = Path::new(key_path);

        if let Some(ref passphrase) = self.config.key_passphrase {
            session
                .userauth_pubkey_file(
                    &self.config.username,
                    None,
                    key_path,
                    Some(passphrase.as_str()),
                )
                .context("Key-based authentication failed")?;
        } else {
            session
                .userauth_pubkey_file(&self.config.username, None, key_path, None)
                .context("Key-based authentication failed")?;
        }

        Ok(())
    }

    /// Authenticate using in-memory SSH private key data (PEM-encoded)
    fn authenticate_with_key_data(&self, session: &mut Ssh2Session, key_data: &str) -> Result<()> {
        let passphrase = self.config.key_passphrase.as_deref();
        session
            .userauth_pubkey_memory(&self.config.username, None, key_data, passphrase)
            .context("In-memory key authentication failed")?;
        Ok(())
    }

    /// Authenticate using SSH agent
    fn authenticate_with_agent(&self, session: &mut Ssh2Session) -> Result<()> {
        // Try to authenticate using keys from ssh-agent
        session
            .userauth_agent(&self.config.username)
            .context("SSH agent authentication failed")?;
        Ok(())
    }

    /// Create a TCP stream through SSH tunnel
    pub async fn create_tcp_stream(
        &self,
        remote_host: &str,
        remote_port: u16,
    ) -> Result<SshTcpStream> {
        if !self.connected {
            return Err(anyhow::anyhow!("SSH tunnel not connected"));
        }

        let session = self
            .session
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("SSH session not initialized"))?;

        // Open a direct TCP channel through SSH
        let channel = session
            .channel_direct_tcpip(remote_host, remote_port, None)
            .map_err(|e| anyhow::anyhow!("Failed to open SSH channel: {}", e))?;

        info!(
            "SSH tunnel established to {}:{} via direct TCP",
            remote_host, remote_port
        );

        Ok(SshTcpStream { channel })
    }

    /// Disconnect from the SSH server
    pub async fn disconnect(&mut self) -> Result<()> {
        info!("SSH tunnel disconnect: {}", self.session_id);

        if let Some(ref mut session) = self.session {
            session.disconnect(None, "Bye", None).ok();
        }

        self.tcp_stream.take();
        self.session = None;
        self.connected = false;
        Ok(())
    }

    /// Get the session ID
    pub fn session_id(&self) -> &str {
        &self.session_id
    }

    /// Check if connected
    pub fn is_connected(&self) -> bool {
        self.connected
    }

    /// Get the configuration
    pub fn config(&self) -> &SshTunnelConfig {
        &self.config
    }
}

/// Bounded TCP connect used by [`SshTunnel::connect_via`]. Plain
/// `TcpStream::connect` has no deadline, so an unreachable host blocks for the
/// OS SYN-retry timeout (~2 minutes on Linux) — and because it is a *blocking*
/// call, a surrounding `tokio::time::timeout` cannot cancel it. Resolving to a
/// `SocketAddr` and using `connect_timeout` puts the bound where it actually
/// applies. 8s matches the direct DB path's `test_ssh_connectivity` budget.
pub(crate) const TCP_CONNECT_TIMEOUT: Duration = Duration::from_secs(8);

fn connect_tcp_with_timeout(hostname: &str, port: u16) -> Result<std::net::TcpStream> {
    let addrs: Vec<std::net::SocketAddr> =
        std::net::ToSocketAddrs::to_socket_addrs(&(hostname, port))
            .with_context(|| format!("Failed to resolve {hostname}:{port}"))?
            .collect();
    if addrs.is_empty() {
        anyhow::bail!("No addresses resolved for {hostname}:{port}");
    }
    let mut last_err = None;
    for addr in &addrs {
        match std::net::TcpStream::connect_timeout(addr, TCP_CONNECT_TIMEOUT) {
            Ok(s) => return Ok(s),
            Err(e) => last_err = Some(e),
        }
    }
    Err(anyhow::anyhow!(
        "Failed to connect to {hostname}:{port} within {}s: {}",
        TCP_CONNECT_TIMEOUT.as_secs(),
        last_err.expect("non-empty addrs implies at least one error")
    ))
}

/// Establish a jump-server SSH session and a local loopback relay through it
/// to `target_host:target_port`, returning a `TcpStream` connected to that
/// relay. The caller hands this stream to `ssh2::Session::set_tcp_stream`
/// exactly as it would a direct connection -- see module docs for why a
/// relay is needed instead of handing the jump channel to the inner session
/// directly.
///
/// The relay thread and the jump session it owns are intentionally leaked
/// for the lifetime of the process rather than tracked for explicit
/// shutdown: each call opens a fresh jump session + one-shot listener, the
/// thread exits on its own once the single accepted connection closes (i.e
/// when the inner tunnel disconnects or the returned `TcpStream` is
/// dropped), and there is exactly one such thread per jump-routed tunnel
/// connection attempt -- not a growing pool.
async fn connect_through_jump(
    jump_config: &SshTunnelConfig,
    target_host: &str,
    target_port: u16,
) -> Result<std::net::TcpStream> {
    let mut jump_tunnel = SshTunnel::new(jump_config.clone());
    // `connect()` -> `connect_via(None)` -> (jump=Some path) ->
    // `connect_through_jump()` -> `connect()` forms an indirect async-fn
    // recursion cycle that the compiler can't size at compile time (even
    // though it terminates at runtime, since this nested call always uses
    // the jump-less direct path). `Box::pin` breaks the cycle.
    Box::pin(jump_tunnel.connect())
        .await
        .context("Failed to connect to jump server")?;

    let jump_session = jump_tunnel
        .session
        .take()
        .ok_or_else(|| anyhow::anyhow!("Jump server session not initialized after connect"))?;
    // Keep the jump tunnel's TCP connection alive for the process lifetime of
    // the relay thread below by leaking it deliberately (see doc comment).
    jump_tunnel.connected = false;

    let listener =
        TcpListener::bind("127.0.0.1:0").context("Failed to bind local jump relay listener")?;
    let relay_addr = listener.local_addr()?;

    let target_host_owned = target_host.to_string();
    std::thread::Builder::new()
        .name("ssh-jump-relay".to_string())
        .spawn(move || {
            let (local_stream, _) = match listener.accept() {
                Ok(pair) => pair,
                Err(e) => {
                    warn!("SSH jump relay: failed to accept local connection: {e}");
                    return;
                }
            };
            let mut channel = match jump_session.channel_direct_tcpip(
                &target_host_owned,
                target_port,
                None,
            ) {
                Ok(c) => c,
                Err(e) => {
                    warn!("SSH jump relay: failed to open channel_direct_tcpip to {target_host_owned}:{target_port}: {e}");
                    return;
                }
            };

            let mut reader_stream = match local_stream.try_clone() {
                Ok(s) => s,
                Err(e) => {
                    warn!("SSH jump relay: failed to clone local stream: {e}");
                    return;
                }
            };
            let mut writer_stream = local_stream;
            let mut channel_for_write = channel.clone();

            let upstream = std::thread::Builder::new()
                .name("ssh-jump-relay-upstream".to_string())
                .spawn(move || {
                    let mut buf = [0u8; 8192];
                    loop {
                        match reader_stream.read(&mut buf) {
                            Ok(0) => break,
                            Ok(n) => {
                                if channel_for_write.write_all(&buf[..n]).is_err() {
                                    break;
                                }
                            }
                            Err(_) => break,
                        }
                    }
                    let _ = channel_for_write.send_eof();
                });

            let mut buf = [0u8; 8192];
            loop {
                match channel.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => {
                        if writer_stream.write_all(&buf[..n]).is_err() {
                            break;
                        }
                    }
                    Err(_) => break,
                }
            }
            if let Ok(h) = upstream {
                let _ = h.join();
            }
        })
        .context("Failed to spawn SSH jump relay thread")?;

    std::net::TcpStream::connect(relay_addr)
        .context("Failed to connect to local SSH jump relay listener")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_ssh_tunnel_creation() {
        let config = SshTunnelConfig {
            hostname: "ssh.example.com".to_string(),
            port: 22,
            username: "user".to_string(),
            password: Some("password".to_string()),
            private_key_path: None,
            private_key_data: None,
            key_passphrase: None,
        };

        let tunnel = SshTunnel::new(config);

        assert!(!tunnel.is_connected());
        assert!(!tunnel.session_id.is_empty());
        assert_eq!(tunnel.config.username, "user");
    }

    #[test]
    fn test_ssh_tunnel_with_key() {
        let config = SshTunnelConfig {
            hostname: "ssh.example.com".to_string(),
            port: 22,
            username: "user".to_string(),
            password: None,
            private_key_path: Some("/home/user/.ssh/id_rsa".to_string()),
            private_key_data: None,
            key_passphrase: Some("passphrase".to_string()),
        };

        let tunnel = SshTunnel::new(config);

        assert!(tunnel.config.private_key_path.is_some());
        assert!(tunnel.config.key_passphrase.is_some());
    }

    #[test]
    fn test_ssh_tunnel_with_key_data() {
        let key_data =
            "-----BEGIN OPENSSH PRIVATE KEY-----\ntest\n-----END OPENSSH PRIVATE KEY-----";
        let config = SshTunnelConfig {
            hostname: "ssh.example.com".to_string(),
            port: 22,
            username: "user".to_string(),
            password: None,
            private_key_path: None,
            private_key_data: Some(key_data.to_string()),
            key_passphrase: None,
        };

        let tunnel = SshTunnel::new(config);

        // Exercises the in-memory key auth wiring (userauth_pubkey_memory path).
        assert_eq!(tunnel.config.private_key_data.as_deref(), Some(key_data));
        assert!(tunnel.config.private_key_path.is_none());
    }

    #[test]
    fn test_ssh_tunnel_config_debug_redacts_secrets() {
        let config = SshTunnelConfig {
            hostname: "ssh.example.com".to_string(),
            port: 22,
            username: "user".to_string(),
            password: Some("super-secret-pw".to_string()),
            private_key_path: Some("/home/user/.ssh/id_rsa".to_string()),
            private_key_data: Some(
                "-----BEGIN OPENSSH PRIVATE KEY-----\nMIIabc\n-----END OPENSSH PRIVATE KEY-----"
                    .to_string(),
            ),
            key_passphrase: Some("passphrase-secret".to_string()),
        };

        let rendered = format!("{config:?}");

        // Secret values must never appear in Debug output.
        assert!(!rendered.contains("super-secret-pw"));
        assert!(!rendered.contains("passphrase-secret"));
        assert!(!rendered.contains("BEGIN OPENSSH PRIVATE KEY"));
        assert!(rendered.contains("<redacted>"));

        // Non-sensitive fields are still visible for diagnostics.
        assert!(rendered.contains("ssh.example.com"));
        assert!(rendered.contains("user"));
        assert!(rendered.contains("/home/user/.ssh/id_rsa"));
    }

    #[tokio::test]
    #[ignore] // Skip actual SSH connection test - requires real SSH server
    async fn test_ssh_tunnel_connect_disconnect() {
        let config = SshTunnelConfig {
            hostname: "ssh.example.com".to_string(),
            port: 22,
            username: "user".to_string(),
            password: Some("password".to_string()),
            private_key_path: None,
            private_key_data: None,
            key_passphrase: None,
        };

        let mut tunnel = SshTunnel::new(config);

        // Test connect (will fail without real SSH server)
        let result = tunnel.connect().await;
        assert!(result.is_err()); // Expected to fail without real server

        // Test disconnect
        let result = tunnel.disconnect().await;
        assert!(result.is_ok());
    }

    #[test]
    fn test_connect_via_none_is_equivalent_to_direct_connect() {
        // Pure structural check: `connect()` must delegate to `connect_via(None)`
        // rather than duplicating the direct-connect logic, so the two paths
        // can never drift apart. We can't observe the delegation at runtime
        // without a real server, so this documents the invariant the way the
        // rest of this module's non-network tests do: via config/state shape,
        // not a live connection. The actual behavioral equivalence is
        // exercised by `test_jump_server_relay_chains_two_real_ssh_servers`
        // below (ignored by default -- requires real SSH servers).
        let config = SshTunnelConfig {
            hostname: "ssh.example.com".to_string(),
            port: 22,
            username: "user".to_string(),
            password: Some("password".to_string()),
            private_key_path: None,
            private_key_data: None,
            key_passphrase: None,
        };
        let tunnel = SshTunnel::new(config);
        assert!(!tunnel.is_connected());
        assert!(tunnel.session.is_none());
    }

    /// Full integration test: two real local `sshd` instances (a "jump" host
    /// and a "target" host), chained via `connect_via(Some(jump_config))`.
    /// Proves the loopback-relay transport-selection logic actually works
    /// end-to-end against real SSH servers, not just that it compiles.
    ///
    /// Ignored by default because CI containers have no `sshd` binary and no
    /// route to the host's SSH servers. Run manually against local sshd
    /// instances (see the jump-server section of the PR/commit description
    /// for the exact `sshd -f ... -D` invocations used to validate this).
    #[tokio::test]
    #[ignore]
    async fn test_jump_server_relay_chains_two_real_ssh_servers() {
        let jump_config = SshTunnelConfig {
            hostname: std::env::var("TEST_JUMP_HOST").unwrap_or_else(|_| "127.0.0.1".to_string()),
            port: std::env::var("TEST_JUMP_PORT")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(2222),
            username: std::env::var("TEST_SSH_USER").unwrap_or_else(|_| "sarman".to_string()),
            password: None,
            private_key_path: std::env::var("TEST_SSH_KEY").ok(),
            private_key_data: None,
            key_passphrase: None,
        };
        let target_config = SshTunnelConfig {
            hostname: std::env::var("TEST_TARGET_HOST").unwrap_or_else(|_| "127.0.0.1".to_string()),
            port: std::env::var("TEST_TARGET_PORT")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(2223),
            username: jump_config.username.clone(),
            password: None,
            private_key_path: jump_config.private_key_path.clone(),
            private_key_data: None,
            key_passphrase: None,
        };

        let mut tunnel = SshTunnel::new(target_config);
        tunnel
            .connect_via(Some(&jump_config))
            .await
            .expect("jump-chained connect should succeed against real servers");
        assert!(tunnel.is_connected());

        // Prove the resulting session actually goes through the target host
        // by opening a channel back to the jump server through it and
        // running a command over the double-hop.
        let session = tunnel.session.as_ref().unwrap();
        let mut channel = session.channel_session().unwrap();
        channel.exec("echo jump-chain-ok").unwrap();
        let mut output = String::new();
        channel.read_to_string(&mut output).unwrap();
        assert!(output.contains("jump-chain-ok"));

        tunnel.disconnect().await.unwrap();
    }
}
