//! Stands in for the desktop file dialogs: uploads and downloads live in one
//! folder, and nothing outside it can be fetched through the download route.

use std::path::{Path, PathBuf};
use std::time::Duration;

/// The collection a file is a plain copy of, going by the name the app gave it.
pub fn evidence_id(path: &Path) -> Option<String> {
    let id = path
        .file_name()?
        .to_str()?
        .strip_prefix("evidence-")?
        .strip_suffix(".zip")?;
    uuid::Uuid::parse_str(id).ok().map(|_| id.to_string())
}

pub struct FileStore {
    root: PathBuf,
}

impl FileStore {
    pub fn new(root: PathBuf) -> Result<Self, String> {
        crate::commands::analysis::create_private_dir(&root).map_err(|e| e.to_string())?;
        let root = root.canonicalize().map_err(|e| e.to_string())?;
        let store = Self { root };
        // Copies a previous run never got to send.
        store.sweep(Duration::ZERO);
        Ok(store)
    }

    /// Remove evidence copies at least `age` old that were never fetched.
    pub fn sweep(&self, age: Duration) {
        let Ok(folders) = std::fs::read_dir(&self.root) else {
            return;
        };
        let files = folders
            .filter_map(Result::ok)
            .filter_map(|folder| std::fs::read_dir(folder.path()).ok())
            .flatten()
            .filter_map(Result::ok);
        for file in files {
            let path = file.path();
            let old = file
                .metadata()
                .and_then(|m| m.modified())
                .is_ok_and(|at| at.elapsed().is_ok_and(|e| e >= age));
            let half_written = path
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with(crate::collect::store::EXPORT_PREFIX));
            if old && (half_written || evidence_id(&path).is_some()) {
                if let Err(e) = std::fs::remove_file(&path) {
                    tracing::warn!("Could not remove an evidence copy: {e}");
                }
            }
        }
    }

    /// A fresh path for a file the browser named. Only the base name is kept.
    pub fn new_path(&self, name: &str) -> Result<PathBuf, String> {
        let base = Path::new(name)
            .file_name()
            .and_then(|n| n.to_str())
            .filter(|n| !n.is_empty() && n.len() <= 200 && !n.chars().any(char::is_control))
            .ok_or("That file name cannot be used")?;
        let dir = self.root.join(uuid::Uuid::now_v7().to_string());
        crate::commands::analysis::create_private_dir(&dir).map_err(|e| e.to_string())?;
        Ok(dir.join(base))
    }

    /// Evidence is encrypted where it is kept, so the plain copy made for a
    /// download does not stay once it has been sent.
    pub fn served(&self, path: &Path) {
        if evidence_id(path).is_some() {
            if let Err(e) = std::fs::remove_file(path) {
                tracing::warn!("Could not remove a served evidence copy: {e}");
            }
        }
    }

    pub fn resolve(&self, path: &str) -> Result<PathBuf, String> {
        let real = Path::new(path)
            .canonicalize()
            .map_err(|_| "No such file".to_string())?;
        if !real.starts_with(&self.root) || !real.is_file() {
            return Err("No such file".into());
        }
        Ok(real)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "0190b5a0-0000-7000-8000-000000000000";

    #[test]
    fn an_evidence_copy_is_recognised_removed_once_served_and_never_left() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("files");
        let store = FileStore::new(root.clone()).unwrap();
        let file = |name: &str| {
            let path = store.new_path(name).unwrap();
            std::fs::write(&path, b"x").unwrap();
            path
        };
        let copy = file(&format!("evidence-{ID}.zip"));
        let report = file("report.pdf");
        assert_eq!(evidence_id(&copy), Some(ID.to_string()));
        assert_eq!(evidence_id(&report), None);
        store.served(&copy);
        store.served(&report);
        assert!(!copy.exists() && report.exists());

        let abandoned = file(&format!("evidence-{ID}.zip"));
        store.sweep(std::time::Duration::from_secs(600));
        assert!(abandoned.exists());
        store.sweep(std::time::Duration::ZERO);
        assert!(!abandoned.exists() && report.exists());

        let cut_off = file(&format!("evidence-{ID}.zip"));
        let half_written = file(".evidence-tmp-abc");
        let _again = FileStore::new(root).unwrap();
        assert!(!cut_off.exists() && !half_written.exists() && report.exists());
    }
}
