//! SSH to a target, optionally through a jump host. No byte is sent with a
//! credential until the server's host key has been accepted.

use super::runner::{Output, Remote};
use crate::remote::ssh_tunnel::SshTunnelConfig;
use base64::Engine;
use sha2::{Digest, Sha256};
use ssh2::{CheckResult, KnownHostFileKind, MethodType, Session};
use std::io::{ErrorKind, Read, Write};
use std::net::{TcpListener, TcpStream, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(8);
/// For each blocking SSH operation.
const OPERATION_TIMEOUT_MS: u32 = 60_000;
/// The runner only reads short answers.
const MAX_STDOUT: usize = 64 * 1024;
const IDLE: Duration = Duration::from_millis(10);
const KEEPALIVE_SECONDS: u32 = 30;
/// Large, so writes stay pipelined: small pieces are several times slower
/// through a jump host.
const UPLOAD_PIECE: usize = 16 * 1024 * 1024;
/// For a whole upload or download; each call also has its own timeout.
const TRANSFER_LIMIT: Duration = Duration::from_secs(30 * 60);
/// How long the relay waits for a side that takes nothing.
const STALLED: Duration = Duration::from_secs(60);

/// A login and the host key fingerprint the user confirmed for it, if any.
pub struct Login {
    pub config: SshTunnelConfig,
    pub host_key: Option<String>,
}

#[derive(Debug)]
pub enum ConnectError {
    /// Not in `known_hosts` and not confirmed: show the fingerprint.
    UnknownHost {
        fingerprint: String,
    },
    ChangedKey(String),
    Failed(String),
}

impl std::fmt::Display for ConnectError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UnknownHost { fingerprint } => {
                write!(f, "Unknown host. Confirm its key first: {fingerprint}")
            }
            Self::ChangedKey(host) => write!(
                f,
                "The host key of {host} has changed. Refusing to connect: \
                 this can mean the connection is being intercepted."
            ),
            Self::Failed(reason) => f.write_str(reason),
        }
    }
}

fn failed(what: &str) -> impl Fn(ssh2::Error) -> ConnectError + '_ {
    move |e| ConnectError::Failed(format!("{what}: {e}"))
}

/// As `ssh-keygen -l` prints it.
pub fn fingerprint(key: &[u8]) -> String {
    let hash = Sha256::digest(key);
    format!(
        "SHA256:{}",
        base64::engine::general_purpose::STANDARD_NO_PAD.encode(hash)
    )
}

/// A confirmed fingerprint decides alone; otherwise `known_hosts` does.
fn check_host_key(
    pinned: Option<&str>,
    known_hosts: &Path,
    host: &str,
    port: u16,
    key: &[u8],
) -> Result<(), ConnectError> {
    let changed = || ConnectError::ChangedKey(format!("{host}:{port}"));
    if let Some(pinned) = pinned {
        return if pinned == fingerprint(key) {
            Ok(())
        } else {
            Err(changed())
        };
    }
    let unknown = || ConnectError::UnknownHost {
        fingerprint: fingerprint(key),
    };
    let session = Session::new().map_err(failed("SSH"))?;
    let mut hosts = session.known_hosts().map_err(failed("known_hosts"))?;
    match hosts.read_file(known_hosts, KnownHostFileKind::OpenSSH) {
        Ok(_) => {}
        Err(_) if !known_hosts.exists() => return Err(unknown()),
        Err(e) => return Err(failed("known_hosts cannot be read")(e)),
    }
    // Another port is another server, so its entry is looked up by its own name
    // and a plain entry for the host says nothing about it.
    let found = if port == 22 {
        hosts.check_port(host, port, key)
    } else {
        hosts.check(&format!("[{host}]:{port}"), key)
    };
    match found {
        CheckResult::Match => Ok(()),
        CheckResult::Mismatch => Err(changed()),
        CheckResult::NotFound => Err(unknown()),
        CheckResult::Failure => Err(ConnectError::Failed(
            "The host key could not be checked".to_string(),
        )),
    }
}

fn tcp(host: &str, port: u16) -> Result<TcpStream, ConnectError> {
    let addresses = (host, port)
        .to_socket_addrs()
        .map_err(|e| ConnectError::Failed(format!("Cannot resolve {host}: {e}")))?;
    let mut last = "no address".to_string();
    for address in addresses {
        match TcpStream::connect_timeout(&address, CONNECT_TIMEOUT) {
            Ok(stream) => return Ok(stream),
            Err(e) => last = e.to_string(),
        }
    }
    Err(ConnectError::Failed(format!(
        "Cannot connect to {host}:{port}: {last}"
    )))
}

fn default_keys() -> impl Iterator<Item = PathBuf> {
    let ssh = dirs::home_dir().map(|home| home.join(".ssh"));
    ["id_ed25519", "id_ecdsa", "id_rsa"]
        .into_iter()
        .filter_map(move |name| ssh.as_ref().map(|dir| dir.join(name)))
        .filter(|path| path.exists())
}

/// Every identity the agent holds: ssh2's shortcut tries only the first.
fn sign_in_with_agent(session: &Session, user: &str) -> Option<()> {
    let mut agent = session.agent().ok()?;
    agent.connect().ok()?;
    agent.list_identities().ok()?;
    for identity in agent.identities().ok()? {
        if agent.userauth(user, &identity).is_ok() {
            break;
        }
    }
    Some(())
}

/// The credential that was given, and only that: trying others first can use up
/// the server's attempts and shows it keys it has no use for. With none given,
/// the agent and then the usual key files.
fn authenticate(session: &Session, config: &SshTunnelConfig) -> Result<(), ConnectError> {
    let user = &config.username;
    let phrase = config.key_passphrase.as_deref();
    let given = config.private_key_data.is_some()
        || config.private_key_path.is_some()
        || config.password.is_some();
    if let Some(key) = &config.private_key_data {
        let _ = session.userauth_pubkey_memory(user, None, key, phrase);
    }
    if !session.authenticated() {
        if let Some(path) = &config.private_key_path {
            let _ = session.userauth_pubkey_file(user, None, Path::new(path), phrase);
        }
    }
    if !session.authenticated() {
        if let Some(password) = &config.password {
            let _ = session.userauth_password(user, password);
        }
    }
    if !given {
        sign_in_with_agent(session, user);
        for path in default_keys() {
            if session.authenticated() {
                break;
            }
            let _ = session.userauth_pubkey_file(user, None, &path, phrase);
        }
    }
    if session.authenticated() {
        Ok(())
    } else {
        Err(ConnectError::Failed(format!(
            "No way of signing in as {user} on {} was accepted",
            config.hostname
        )))
    }
}

/// Asked for one at a time when the first key offered is not the one on file.
const KEY_TYPES: [&str; 3] = [
    "ssh-ed25519",
    "ecdsa-sha2-nistp256,ecdsa-sha2-nistp384,ecdsa-sha2-nistp521",
    "rsa-sha2-512,rsa-sha2-256,ssh-rsa",
];

/// Handshake, asking for `key_type` if given, and check the host key.
fn handshake(
    stream: TcpStream,
    login: &Login,
    known_hosts: &Path,
    key_type: Option<&str>,
) -> Result<Session, ConnectError> {
    let config = &login.config;
    let mut session = Session::new().map_err(failed("SSH"))?;
    session.set_timeout(OPERATION_TIMEOUT_MS);
    if let Some(key_type) = key_type {
        session
            .method_pref(MethodType::HostKey, key_type)
            .map_err(failed("SSH"))?;
    }
    session.set_tcp_stream(stream);
    session
        .handshake()
        .map_err(failed("SSH handshake failed"))?;
    let (key, _) = session
        .host_key()
        .ok_or_else(|| ConnectError::Failed("The server sent no host key".to_string()))?;
    check_host_key(
        login.host_key.as_deref(),
        known_hosts,
        &config.hostname,
        config.port,
        key,
    )?;
    Ok(session)
}

/// Connect, accept the host key, then sign in. A server has one key per type
/// and `known_hosts` may hold any of them, so each is tried before refusing.
fn session_over(
    open: &dyn Fn() -> Result<TcpStream, ConnectError>,
    login: &Login,
    known_hosts: &Path,
) -> Result<Session, ConnectError> {
    let session = match handshake(open()?, login, known_hosts, None) {
        Ok(session) => session,
        Err(first @ (ConnectError::ChangedKey(_) | ConnectError::UnknownHost { .. })) => {
            let mut other = None;
            for key_type in KEY_TYPES {
                if let Ok(session) = handshake(open()?, login, known_hosts, Some(key_type)) {
                    other = Some(session);
                    break;
                }
            }
            other.ok_or(first)?
        }
        Err(error) => return Err(error),
    };
    authenticate(&session, &login.config)?;
    Ok(session)
}

/// Pass bytes between a local socket and a channel on the jump host until
/// either closes. One thread and no blocking calls: a blocked read would hold
/// the session while the other direction waits for it.
fn shuttle(
    session: &Session,
    local: &mut TcpStream,
    channel: &mut ssh2::Channel,
) -> std::io::Result<()> {
    let mut piece = [0u8; 32 * 1024];
    let idle = |e: &std::io::Error| e.kind() == ErrorKind::WouldBlock;
    loop {
        let mut moved = false;
        match local.read(&mut piece) {
            Ok(0) => return Ok(()),
            Ok(n) => {
                write_all(channel, &piece[..n])?;
                moved = true;
            }
            Err(e) if idle(&e) => {}
            Err(e) => return Err(e),
        }
        match channel.read(&mut piece) {
            Ok(0) if channel.eof() => return Ok(()),
            Ok(n) => {
                write_all(local, &piece[..n])?;
                moved |= n > 0;
            }
            Err(e) if idle(&e) => {}
            Err(e) => return Err(e),
        }
        if !moved {
            let _ = session.keepalive_send();
            std::thread::sleep(IDLE);
        }
    }
}

fn write_all(to: &mut impl Write, mut bytes: &[u8]) -> std::io::Result<()> {
    let mut moved_at = Instant::now();
    while !bytes.is_empty() {
        match to.write(bytes) {
            Ok(0) => return Err(ErrorKind::WriteZero.into()),
            Ok(n) => {
                bytes = &bytes[n..];
                moved_at = Instant::now();
            }
            Err(e) if e.kind() == ErrorKind::WouldBlock => {
                if moved_at.elapsed() > STALLED {
                    return Err(ErrorKind::TimedOut.into());
                }
                std::thread::sleep(IDLE);
            }
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

/// A local socket whose other end reaches `host:port` from the jump host.
fn through(session: Session, host: &str, port: u16) -> Result<TcpStream, ConnectError> {
    let io = |e: std::io::Error| ConnectError::Failed(format!("Jump host relay: {e}"));
    let mut channel = session
        .channel_direct_tcpip(host, port, None)
        .map_err(failed("The jump host cannot reach the target"))?;
    let listener = TcpListener::bind("127.0.0.1:0").map_err(io)?;
    let near = TcpStream::connect(listener.local_addr().map_err(io)?).map_err(io)?;
    let (mut far, from) = listener.accept().map_err(io)?;
    // Another local process could have connected first.
    if from != near.local_addr().map_err(io)? {
        return Err(ConnectError::Failed(
            "Jump host relay was intercepted".into(),
        ));
    }
    far.set_nonblocking(true).map_err(io)?;
    session.set_blocking(false);
    keepalive(&session, true);
    std::thread::Builder::new()
        .name("evidence-jump-relay".to_string())
        .spawn(move || {
            if let Err(e) = shuttle(&session, &mut far, &mut channel) {
                tracing::warn!(error = %e, "evidence jump relay ended");
            }
            drop(session);
        })
        .map_err(io)?;
    Ok(near)
}

/// Keep firewalls from dropping a silent connection. Only while non-blocking:
/// with an interval set, libssh2 no longer times out blocking calls.
fn keepalive(session: &Session, on: bool) {
    session.set_keepalive(false, if on { KEEPALIVE_SECONDS } else { 0 });
}

pub struct SshRemote {
    session: Session,
}

pub fn connect(
    target: &Login,
    jump: Option<&Login>,
    known_hosts: &Path,
) -> Result<SshRemote, ConnectError> {
    let (host, port) = (&target.config.hostname, target.config.port);
    let open = || match jump {
        None => tcp(host, port),
        Some(jump) => {
            let to_jump = || tcp(&jump.config.hostname, jump.config.port);
            through(session_over(&to_jump, jump, known_hosts)?, host, port)
        }
    };
    Ok(SshRemote {
        session: session_over(&open, target, known_hosts)?,
    })
}

impl Remote for SshRemote {
    fn exec(&mut self, command: &str, limit: Duration) -> Result<Output, String> {
        let error = |e: ssh2::Error| format!("The command could not be run: {e}");
        let mut channel = self.session.channel_session().map_err(error)?;
        channel.exec(command).map_err(error)?;
        // Both streams are drained, or a full stderr would stall the command.
        self.session.set_blocking(false);
        keepalive(&self.session, true);
        let started = Instant::now();
        let mut stdout = Vec::new();
        let mut piece = [0u8; 8192];
        let drained: Result<(), String> = loop {
            let mut moved = false;
            let read = match channel.read(&mut piece) {
                Ok(n) => {
                    let room = MAX_STDOUT.saturating_sub(stdout.len());
                    stdout.extend_from_slice(&piece[..n.min(room)]);
                    moved |= n > 0;
                    Ok(())
                }
                Err(e) if e.kind() == ErrorKind::WouldBlock => Ok(()),
                Err(e) => Err(e),
            };
            let errors = match channel.stderr().read(&mut piece) {
                Ok(n) => {
                    moved |= n > 0;
                    Ok(())
                }
                Err(e) if e.kind() == ErrorKind::WouldBlock => Ok(()),
                Err(e) => Err(e),
            };
            if let Err(e) = read.and(errors) {
                break Err(format!("The connection was lost: {e}"));
            }
            if !moved && channel.eof() {
                break Ok(());
            }
            // Checked every time: a target that never stops talking is cut off.
            if started.elapsed() > limit {
                break Err("The command took too long".to_string());
            }
            if !moved {
                let _ = self.session.keepalive_send();
                std::thread::sleep(IDLE);
            }
        };
        keepalive(&self.session, false);
        self.session.set_blocking(true);
        drained?;
        channel.close().map_err(error)?;
        channel.wait_close().map_err(error)?;
        Ok(Output {
            status: channel.exit_status().map_err(error)?,
            stdout: String::from_utf8_lossy(&stdout).into_owned(),
        })
    }

    fn upload(&mut self, path: &str, bytes: &[u8]) -> Result<(), String> {
        let error = |e: String| format!("Upload failed: {e}");
        let sftp = self.session.sftp().map_err(|e| error(e.to_string()))?;
        let mut file = sftp
            .create(Path::new(path))
            .map_err(|e| error(e.to_string()))?;
        let started = Instant::now();
        for piece in bytes.chunks(UPLOAD_PIECE) {
            if started.elapsed() > TRANSFER_LIMIT {
                return Err(error("it took too long".to_string()));
            }
            file.write_all(piece).map_err(|e| error(e.to_string()))?;
        }
        Ok(())
    }

    fn download(&mut self, path: &str, to: &mut dyn Write, max: u64) -> Result<u64, String> {
        let error = |e: String| format!("Download failed: {e}");
        let sftp = self.session.sftp().map_err(|e| error(e.to_string()))?;
        let mut file = sftp
            .open(Path::new(path))
            .map_err(|e| error(e.to_string()))?;
        let mut piece = vec![0u8; 256 * 1024];
        let mut total = 0u64;
        let started = Instant::now();
        loop {
            if started.elapsed() > TRANSFER_LIMIT {
                return Err(error("it took too long".to_string()));
            }
            let read = file.read(&mut piece).map_err(|e| error(e.to_string()))?;
            if read == 0 {
                return Ok(total);
            }
            total += read as u64;
            if total > max {
                return Err("The collection is larger than the limit".to_string());
            }
            to.write_all(&piece[..read])
                .map_err(|e| error(e.to_string()))?;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Two different ed25519 public keys made for this test.
    const KEY_A: &str = "AAAAC3NzaC1lZDI1NTE5AAAAIAEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEB";
    const KEY_B: &str = "AAAAC3NzaC1lZDI1NTE5AAAAIAICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgIC";

    fn blob(key: &str) -> Vec<u8> {
        base64::engine::general_purpose::STANDARD
            .decode(key)
            .unwrap()
    }

    fn known(line: &str) -> tempfile::NamedTempFile {
        let file = tempfile::NamedTempFile::new().unwrap();
        std::fs::write(file.path(), format!("{line}\n")).unwrap();
        file
    }

    fn check(
        pinned: Option<&str>,
        file: &std::path::Path,
        host: &str,
        port: u16,
        key: &str,
    ) -> Result<(), ConnectError> {
        check_host_key(pinned, file, host, port, &blob(key))
    }

    #[test]
    fn a_host_in_known_hosts_is_trusted_and_a_changed_key_refused() {
        let file = known(&format!("web.example ssh-ed25519 {KEY_A}"));
        assert!(check(None, file.path(), "web.example", 22, KEY_A).is_ok());
        assert!(matches!(
            check(None, file.path(), "web.example", 22, KEY_B),
            Err(ConnectError::ChangedKey(_))
        ));
    }

    #[test]
    fn another_port_is_another_host() {
        let file = known(&format!("[web.example]:2222 ssh-ed25519 {KEY_A}"));
        assert!(check(None, file.path(), "web.example", 2222, KEY_A).is_ok());
        assert!(matches!(
            check(None, file.path(), "web.example", 2223, KEY_A),
            Err(ConnectError::UnknownHost { .. })
        ));
    }

    #[test]
    fn a_plain_entry_says_nothing_about_another_port() {
        let file = known(&format!(
            "h ssh-ed25519 {KEY_A}\n[h]:2222 ssh-ed25519 {KEY_B}"
        ));
        assert!(matches!(
            check(None, file.path(), "h", 2222, KEY_A),
            Err(ConnectError::ChangedKey(_))
        ));
        assert!(check(None, file.path(), "h", 2222, KEY_B).is_ok());
        assert!(matches!(
            check(None, file.path(), "h", 2223, KEY_A),
            Err(ConnectError::UnknownHost { .. })
        ));
    }

    #[test]
    fn an_unknown_host_is_refused_with_its_fingerprint_to_confirm() {
        let missing = std::path::Path::new("/nonexistent/known_hosts");
        let Err(ConnectError::UnknownHost { fingerprint }) = check(None, missing, "h", 22, KEY_A)
        else {
            panic!("expected an unknown host")
        };
        assert!(fingerprint.starts_with("SHA256:"), "{fingerprint}");
        // Once confirmed, that key is accepted and no other.
        assert!(check(Some(&fingerprint), missing, "h", 22, KEY_A).is_ok());
        assert!(matches!(
            check(Some(&fingerprint), missing, "h", 22, KEY_B),
            Err(ConnectError::ChangedKey(_))
        ));
    }

    #[test]
    fn a_pinned_key_wins_over_known_hosts() {
        let file = known(&format!("h ssh-ed25519 {KEY_B}"));
        let pinned = fingerprint(&blob(KEY_A));
        assert!(matches!(
            check(Some(&pinned), file.path(), "h", 22, KEY_B),
            Err(ConnectError::ChangedKey(_))
        ));
    }

    /// Needs an SSH server, as below.
    #[test]
    #[ignore]
    fn live_a_target_that_never_stops_talking_is_cut_off() {
        let env = |name: &str| std::env::var(name).unwrap();
        let login = Login {
            config: SshTunnelConfig {
                hostname: env("TRCAA_SSH_TEST_HOST"),
                port: env("TRCAA_SSH_TEST_PORT").parse().unwrap(),
                username: env("TRCAA_SSH_TEST_USER"),
                password: None,
                private_key_path: std::env::var("TRCAA_SSH_TEST_KEY").ok(),
                private_key_data: None,
                key_passphrase: None,
            },
            host_key: std::env::var("TRCAA_SSH_TEST_HOST_KEY").ok(),
        };
        let mut remote = match connect(&login, None, Path::new("/nonexistent")) {
            Ok(remote) => remote,
            Err(e) => panic!("{e}"),
        };
        // Silent long enough for a keepalive to be sent; the session survives.
        let quiet = remote.exec("sleep 35", Duration::from_secs(60)).unwrap();
        assert_eq!(quiet.status, 0);
        let started = std::time::Instant::now();
        assert!(remote.exec("yes", Duration::from_secs(2)).is_err());
        assert!(started.elapsed() < Duration::from_secs(10));
    }

    /// Needs an SSH server; see the ticket for how to start one.
    #[test]
    #[ignore]
    fn live_collects_from_a_target() {
        use crate::collect::{artifacts::Collection, binaries, results, runner};
        let env = |name: &str| std::env::var(name).ok();
        let need = |name: &str| env(name).unwrap_or_else(|| panic!("set {name}"));
        let hop = |prefix: &str| Login {
            config: SshTunnelConfig {
                hostname: need(&format!("{prefix}_HOST")),
                port: need(&format!("{prefix}_PORT")).parse().unwrap(),
                username: need(&format!("{prefix}_USER")),
                password: None,
                private_key_path: env("TRCAA_SSH_TEST_KEY"),
                private_key_data: None,
                key_passphrase: None,
            },
            host_key: env(&format!("{prefix}_HOST_KEY")),
        };
        let target = hop("TRCAA_SSH_TEST");
        let jump = env("TRCAA_SSH_JUMP_HOST").map(|_| hop("TRCAA_SSH_JUMP"));
        let known = std::path::PathBuf::from(
            env("TRCAA_SSH_TEST_KNOWN_HOSTS").unwrap_or_else(|| "/nonexistent/known_hosts".into()),
        );
        let mut remote = match connect(&target, jump.as_ref(), &known) {
            Ok(remote) => remote,
            Err(e) => panic!("{e}"),
        };
        let binaries_dir = need("TRCAA_VELOCIRAPTOR_DIR");
        let mut archive = Vec::new();
        let request = runner::Request {
            collections: &Collection::ALL,
            sudo: env("TRCAA_SSH_TEST_SUDO").is_some(),
            max_bytes: 512 * 1024 * 1024,
        };
        let collected = runner::run(
            &mut remote,
            &request,
            |p| binaries::load(std::path::Path::new(&binaries_dir), p),
            &mut archive,
        )
        .map_err(|f| f.message)
        .unwrap();
        assert_eq!(collected.leftover, None);
        let summary =
            results::inspect(std::io::Cursor::new(archive), &collected.artifacts).unwrap();
        println!("{collected:?}\n{summary:#?}");
    }
}
