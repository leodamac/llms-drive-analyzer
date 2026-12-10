#![allow(dead_code)]
//! Rotating file logger for llms-drive-analyzer (writes to `<data_dir>/logs/llms-drive-analyzer.log`).

fn format_unix_ts(secs: u64) -> String {
    format!("{}", secs)
}
use parking_lot::Mutex;
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};

const MAX_LOG_BYTES: u64 = 2 * 1024 * 1024;
const LOG_FILE_NAME: &str = "llms-drive-analyzer.log";
const LOG_BACKUP_NAME: &str = "llms-drive-analyzer.log.1";

struct LogState {
    path: PathBuf,
    file: File,
}

static LOGGER: OnceLock<Mutex<LogState>> = OnceLock::new();

fn now_utc_iso() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    format_unix_ts(secs)
}

fn rotate_if_needed(path: &Path, max_bytes: u64) {
    let Ok(meta) = fs::metadata(path) else {
        return;
    };
    if meta.len() <= max_bytes {
        return;
    }
    let backup = path
        .parent()
        .map(|p| p.join(LOG_BACKUP_NAME))
        .unwrap_or_else(|| PathBuf::from(LOG_BACKUP_NAME));
    if backup.exists() {
        let _ = fs::remove_file(&backup);
    }
    let _ = fs::rename(path, backup);
}

/// Initialize the rotating file logger under `<data_dir>/logs/drive-analyzer.log`
/// and install a panic hook so crashes are captured on disk even with no console window.
pub fn init(data_dir: &Path) -> Option<PathBuf> {
    if let Some(existing) = LOGGER.get() {
        return Some(existing.lock().path.clone());
    }

    let logs_dir = data_dir.join("logs");
    if fs::create_dir_all(&logs_dir).is_err() {
        return None;
    }

    let log_path = logs_dir.join(LOG_FILE_NAME);
    rotate_if_needed(&log_path, MAX_LOG_BYTES);

    let file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(&log_path)
        .ok()?;

    let _ = LOGGER.set(Mutex::new(LogState {
        path: log_path.clone(),
        file,
    }));

    let prev_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |panic_info| {
        error(&format!("PANIC: {}", panic_info));
        prev_hook(panic_info);
    }));

    let exe_str = std::env::current_exe()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|_| "<unknown>".to_string());
    info(&format!(
        "Drive Analyzer v{} started (exe={}, data_dir={})",
        env!("CARGO_PKG_VERSION"),
        exe_str,
        data_dir.display()
    ));

    Some(log_path)
}

pub fn log_file_path() -> Option<PathBuf> {
    LOGGER.get().map(|m| m.lock().path.clone())
}

fn write_line(level: &str, msg: &str) {
    let Some(lock) = LOGGER.get() else {
        return;
    };
    let mut st = lock.lock();
    let _ = writeln!(st.file, "[{}] [{}] {}", now_utc_iso(), level, msg);
    let _ = st.file.flush();
}

pub fn info(msg: &str) {
    write_line("INFO", msg);
}

pub fn warn(msg: &str) {
    write_line("WARN", msg);
}

pub fn error(msg: &str) {
    write_line("ERROR", msg);
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn rotate_if_needed_rotates_oversized_log() {
        let dir = TempDir::new().unwrap();
        let log_path = dir.path().join(LOG_FILE_NAME);
        let backup_path = dir.path().join(LOG_BACKUP_NAME);

        fs::write(&log_path, vec![b'x'; 128]).unwrap();
        rotate_if_needed(&log_path, 64);

        assert!(!log_path.exists());
        assert!(backup_path.exists());
        assert_eq!(fs::metadata(&backup_path).unwrap().len(), 128);
    }
}
