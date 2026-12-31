//! Stands in for the desktop file dialogs: uploads and downloads live in one
//! folder, and nothing outside it can be fetched through the download route.

use std::path::{Path, PathBuf};

pub struct FileStore {
    root: PathBuf,
}

impl FileStore {
    pub fn new(root: PathBuf) -> Result<Self, String> {
        crate::commands::analysis::create_private_dir(&root).map_err(|e| e.to_string())?;
        let root = root.canonicalize().map_err(|e| e.to_string())?;
        Ok(Self { root })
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
