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
    if !original.exists() {
        return Err(anyhow!("Cannot backup non-existent file: {}", original.display()));
    }
    let dir = backups_dir()?;
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let fname = original
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "file".to_string());
    let id = format!("{}_{}", ts, fname.replace(['\\', '/', ':'], "_"));
    let backup_path = dir.join(&id);
    fs::copy(original, &backup_path).with_context(|| {
        format!(
            "Failed copying {} to backup {}",
            original.display(),
            backup_path.display()
        )
    })?;
    let size_bytes = fs::metadata(&backup_path).map(|m| m.len()).unwrap_or(0);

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
    fs::write(&meta_path, serde_json::to_string_pretty(&entry)?)?;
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
