//! Decrypted kubeconfigs for interactive sessions.
//!
//! They live in an app-owned, owner-only directory and are removed when the
//! session that uses them ends. Each running instance has its own
//! subdirectory, held by an OS file lock, so that start-up can purge whatever
//! a dead instance left behind without touching a live one's files.

use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// This instance's directory. The lock is released by the OS when the process
/// exits, however it exits.
pub struct SessionDir {
    path: PathBuf,
    _lock: File,
}

/// A session's kubeconfig; the file is deleted when this is dropped.
#[derive(Debug)]
pub struct SessionKubeconfig(PathBuf);

impl SessionKubeconfig {
    pub fn path(&self) -> &Path {
        &self.0
    }

    /// Hand the file to an owner that will delete it itself.
    pub fn keep(mut self) -> PathBuf {
        // An empty path makes the drop a no-op.
        std::mem::take(&mut self.0)
    }
}

impl SessionDir {
    /// Purge what dead instances left in `base`, then claim a directory.
    pub fn create(base: &Path) -> Result<Self, String> {
        let io = |e: std::io::Error| format!("Failed to prepare session directory: {e}");
        create_private_dir(base).map_err(io)?;
        purge(base);

        let name = uuid::Uuid::now_v7().to_string();
        // Locked before the directory exists, so a concurrent purge never
        // sees an unowned directory that is about to be used.
        let lock = File::create(base.join(format!("{name}.lock"))).map_err(io)?;
        lock.try_lock()
            .map_err(|e| format!("Failed to lock session directory: {e}"))?;
        let path = base.join(name);
        create_private_dir(&path).map_err(io)?;
        Ok(Self { path, _lock: lock })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Write `content` (subject to the TLS policy) for one session.
    pub fn write(&self, content: &str) -> Result<SessionKubeconfig, String> {
        let file = SessionKubeconfig(
            self.path
                .join(format!("kubeconfig-{}.yaml", uuid::Uuid::now_v7())),
        );
        crate::shell::kubeconfig::write_kubeconfig_file(&file.0, content)?;
        Ok(file)
    }
}

/// Run a session's I/O, keeping its kubeconfig alive exactly that long.
pub async fn run_owning<F: std::future::Future>(
    kubeconfig: Option<SessionKubeconfig>,
    session: F,
) -> F::Output {
    let output = session.await;
    drop(kubeconfig);
    output
}

impl Drop for SessionKubeconfig {
    fn drop(&mut self) {
        if let Err(e) = std::fs::remove_file(&self.0) {
            if e.kind() != std::io::ErrorKind::NotFound {
                tracing::warn!("Failed to remove temp kubeconfig {}: {e}", self.0.display());
            }
        }
    }
}

fn create_private_dir(path: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

/// Remove everything in `base` that no live instance holds a lock for.
fn purge(base: &Path) {
    let Ok(entries) = std::fs::read_dir(base) else {
        return;
    };
    for entry in entries.filter_map(Result::ok) {
        let path = entry.path();
        if path.extension().is_some_and(|e| e == "lock") {
            continue;
        }
        let lock_path = base.join(format!("{}.lock", entry.file_name().to_string_lossy()));
        let removed = match File::open(&lock_path) {
            // Held here until the directory is gone.
            Ok(lock) => match lock.try_lock() {
                Ok(()) => {
                    let removed = remove_entry(&path);
                    let _ = std::fs::remove_file(&lock_path);
                    removed
                }
                Err(_) => continue,
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => remove_entry(&path),
            Err(e) => Err(e),
        };
        if let Err(e) = removed {
            tracing::warn!("Failed to purge {}: {e}", path.display());
        }
    }
}

fn remove_entry(path: &Path) -> std::io::Result<()> {
    if std::fs::symlink_metadata(path)?.is_dir() {
        std::fs::remove_dir_all(path)
    } else {
        std::fs::remove_file(path)
    }
}

static INSTANCE_DIR: OnceLock<SessionDir> = OnceLock::new();

/// Call once at start-up.
pub fn init(app_data_dir: &Path) -> Result<(), String> {
    let dir = SessionDir::create(&app_data_dir.join("session-kubeconfigs"))?;
    let _ = INSTANCE_DIR.set(dir);
    Ok(())
}

/// This instance's directory, once `init` has succeeded.
pub fn instance_dir() -> Option<&'static Path> {
    INSTANCE_DIR.get().map(SessionDir::path)
}

/// Write a kubeconfig for a new session into this instance's directory.
pub fn write(content: &str) -> Result<SessionKubeconfig, String> {
    INSTANCE_DIR
        .get()
        .ok_or_else(|| "Session kubeconfig directory is unavailable".to_string())?
        .write(content)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn startup_purges_dead_instances_and_spares_live_ones() {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().join("sessions");

        let dead = base.join("dead");
        std::fs::create_dir_all(&dead).unwrap();
        std::fs::write(dead.join("kubeconfig"), "secret").unwrap();
        std::fs::write(base.join("dead.lock"), "").unwrap();
        std::fs::create_dir_all(base.join("no-lock")).unwrap();
        std::fs::write(base.join("stray"), "secret").unwrap();

        let live = SessionDir::create(&base).unwrap();
        let live_file = live.write("a: b").unwrap();
        let second = SessionDir::create(&base).unwrap();

        assert!(!dead.exists());
        assert!(!base.join("dead.lock").exists());
        assert!(!base.join("no-lock").exists());
        assert!(!base.join("stray").exists());
        assert!(
            live_file.path().exists(),
            "a live instance's file was purged"
        );
        assert_ne!(live.path(), second.path());

        let live_path = live.path().to_path_buf();
        std::mem::forget(live_file);
        drop(live);
        let _third = SessionDir::create(&base).unwrap();
        assert!(
            !live_path.exists(),
            "a dead instance's files must be purged"
        );
    }

    #[cfg(unix)]
    #[test]
    fn directories_and_files_are_owner_only() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().join("sessions");
        let dir = SessionDir::create(&base).unwrap();
        let file = dir.write("a: b").unwrap();
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&base), 0o700);
        assert_eq!(mode(dir.path()), 0o700);
        assert_eq!(mode(file.path()), 0o600);
    }

    #[tokio::test]
    async fn the_file_lives_exactly_as_long_as_the_session() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = SessionDir::create(tmp.path()).unwrap();
        let file = dir.write("a: b").unwrap();
        let path = file.path().to_path_buf();
        let (end, ended) = tokio::sync::oneshot::channel::<()>();
        let task = tokio::spawn(run_owning(Some(file), ended));
        tokio::task::yield_now().await;
        assert!(path.exists());
        end.send(()).unwrap();
        task.await.unwrap().unwrap();
        assert!(!path.exists());
    }
}
