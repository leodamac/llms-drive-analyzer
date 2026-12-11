//! Safe backup manager for all file mutations (GUI or MCP).
//! Stores timestamped copies + metadata in `<data_local_dir>/llms-drive-analyzer/backups/`
//! so users can easily restore or permanently delete any modified config/skill/rule.

use anyhow::{anyhow, Context, Result};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BackupEntry {
    pub id: String,
    pub timestamp: u64,
    pub original_path: String,
    pub backup_path: String,
    pub actor: String, // "mcp" | "gui" | "cli"
    pub reason: String,
    pub size_bytes: u64,
}

pub fn backups_dir() -> Result<PathBuf> {
    let base = dirs::data_local_dir()
        .ok_or_else(|| anyhow!("Unable to resolve data_local_dir for backups"))?;
    let dir = base.join("llms-drive-analyzer").join("backups");
    fs::create_dir_all(&dir)?;
    Ok(dir)
}

/// Creates a timestamped backup of `original` before modifying it.
pub fn create_backup(original: &Path, actor: &str, reason: &str) -> Result<BackupEntry> {
    create_backup_in(original, actor, reason, &backups_dir()?)
}

fn create_backup_in(original: &Path, actor: &str, reason: &str, dir: &Path) -> Result<BackupEntry> {
    if !original.is_file() {
        return Err(anyhow!(
            "Cannot backup non-existent file: {}",
            original.display()
        ));
    }
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let mut staged = tempfile::Builder::new()
        .prefix("backup-")
        .tempfile_in(dir)?;
    let mut source = fs::File::open(original)
        .with_context(|| format!("Failed opening {}", original.display()))?;
    let size_bytes = std::io::copy(&mut source, staged.as_file_mut())?;
    staged.as_file().sync_all()?;
    let backup_path = staged.path().to_path_buf();
    let id = backup_path
        .file_name()
        .context("Backup has no file name")?
        .to_string_lossy()
        .into_owned();

    let entry = BackupEntry {
        id: id.clone(),
        timestamp: ts,
        original_path: original.to_string_lossy().into_owned(),
        backup_path: backup_path.to_string_lossy().into_owned(),
        actor: actor.to_string(),
        reason: reason.to_string(),
        size_bytes,
    };

    let meta_path = dir.join(format!("{}.meta.json", id));
    let mut metadata = tempfile::NamedTempFile::new_in(dir)?;
    serde_json::to_writer_pretty(metadata.as_file_mut(), &entry)?;
    metadata.as_file().sync_all()?;
    metadata.persist_noclobber(&meta_path)?;
    if let Err(error) = staged.keep() {
        let _ = fs::remove_file(&meta_path);
        return Err(error.into());
    }
    Ok(entry)
}

/// Lists all saved backups sorted newest-first.
pub fn list_backups() -> Vec<BackupEntry> {
    let Ok(dir) = backups_dir() else {
        return Vec::new();
    };
    let mut entries = Vec::new();
    if let Ok(rd) = fs::read_dir(&dir) {
        for item in rd.flatten() {
            let p = item.path();
            if p.file_name()
                .map(|n| n.to_string_lossy().ends_with(".meta.json"))
                .unwrap_or(false)
            {
                if let Ok(text) = fs::read_to_string(&p) {
                    if let Ok(entry) = serde_json::from_str::<BackupEntry>(&text) {
                        if Path::new(&entry.backup_path).exists() {
                            entries.push(entry);
                        }
                    }
                }
            }
        }
    }
    entries.sort_by_key(|e| std::cmp::Reverse(e.timestamp));
    entries
}

/// Restores a backup back to its `original_path`.
pub fn restore_backup(entry: &BackupEntry) -> Result<()> {
    let src = Path::new(&entry.backup_path);
    let dst = Path::new(&entry.original_path);
    if let Some(parent) = dst.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::copy(src, dst)
        .with_context(|| format!("Failed restoring {} -> {}", src.display(), dst.display()))?;
    Ok(())
}

/// Permanently deletes a backup file and its metadata.
pub fn delete_backup(entry: &BackupEntry) -> Result<()> {
    let bp = Path::new(&entry.backup_path);
    if bp.exists() {
        fs::remove_file(bp)?;
    }
    let meta = PathBuf::from(format!("{}.meta.json", entry.backup_path));
    if meta.exists() {
        fs::remove_file(meta)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn immediate_backups_of_the_same_name_keep_both_versions() {
        let root = tempfile::tempdir().unwrap();
        let source = root.path().join("settings.json");
        fs::write(&source, "first").unwrap();
        let first = create_backup_in(&source, "test", "first", root.path()).unwrap();
        fs::write(&source, "second").unwrap();
        let second = create_backup_in(&source, "test", "second", root.path()).unwrap();
        assert_ne!(first.id, second.id);
        assert_eq!(fs::read_to_string(first.backup_path).unwrap(), "first");
        assert_eq!(fs::read_to_string(second.backup_path).unwrap(), "second");
    }
}
