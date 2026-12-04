//! Core serializable data models for scans, folder explorer, duplicates, and proposals.

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::time::Instant;

#[derive(Debug, Clone)]
pub struct FileRecord {
    pub drive: String,
    pub path: String,
    pub dir_path: String,
    pub name: String,
    pub ext: String,
    pub size: u64,
    pub mtime: u64,
    pub is_cloud_only: bool,
    pub scope: &'static str,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DriveSummary {
    pub root: String,
    pub drive_label: String,
    pub total_bytes: u64,
    pub used_bytes: u64,
    pub free_bytes: u64,
    pub scanned_files: u64,
    pub scanned_bytes: u64,
    pub skipped_errors: u64,
    pub scan_seconds: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FolderNode {
    pub path: String,
    pub drive: String,
    pub bytes: u64,
    pub files: u64,
    pub depth: usize,
    pub max_mtime: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CategoryStat {
    pub category: String,
    pub bytes: u64,
    pub files: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LargeFile {
    pub path: String,
    pub name: String,
    pub ext: String,
    pub size: u64,
    pub scope: String,
    pub mtime: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DuplicateCopy {
    pub drive: String,
    pub path: String,
    pub dir_path: String,
    pub scope: String,
    pub mtime: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DuplicateGroup {
    pub hash: String,
    pub name: String,
    pub size: u64,
    pub count: usize,
    pub reclaimable_bytes: u64,
    pub drives: Vec<String>,
    pub suggested_keep: String,
    pub copies: Vec<DuplicateCopy>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OverlappingFolderPair {
    pub dir_a: String,
    pub dir_b: String,
    pub shared_files: usize,
    pub shared_bytes: u64,
    pub samples: Vec<String>,
    pub kind: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DuplicateSummary {
    pub candidate_files: usize,
    pub candidate_groups: usize,
    pub partial_survivors: usize,
    pub exact_dup_groups: usize,
    pub user_dup_groups: usize,
    pub user_reclaimable_bytes: u64,
    pub cross_drive_reclaimable_bytes: u64,
    pub same_drive_reclaimable_bytes: u64,
    pub app_pkg_dup_groups: usize,
    pub app_pkg_reclaimable_bytes: u64,
    pub total_reclaimable_bytes: u64,
    pub hash_seconds: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DuplicateReport {
    pub summary: DuplicateSummary,
    pub cross_drive_user: Vec<DuplicateGroup>,
    pub same_drive_user: Vec<DuplicateGroup>,
    pub app_pkg_groups: Vec<DuplicateGroup>,
    pub overlapping_folders: Vec<OverlappingFolderPair>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CacheLocation {
    pub path: String,
    pub bytes: u64,
    pub files: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SafeCacheCategory {
    pub category: String,
    pub bytes: u64,
    pub files: u64,
    pub top_locations: Vec<CacheLocation>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SafeReclaimable {
    pub total_bytes: u64,
    pub categories: Vec<SafeCacheCategory>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ArchiveExtractedPair {
    pub archive_path: String,
    pub archive_size: u64,
    pub folder_path: String,
    pub folder_size: u64,
    pub reclaimable_bytes: u64,
    pub same_parent: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MultiVersionItem {
    pub name: String,
    pub path: String,
    pub kind: String,
    pub size: u64,
    pub version: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MultiVersionGroup {
    pub product_key: String,
    pub count: usize,
    pub total_bytes: u64,
    pub reclaimable_bytes: u64,
    pub items: Vec<MultiVersionItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DevBuildFolder {
    pub kind: String,
    pub path: String,
    pub bytes: u64,
    pub files: u64,
    pub max_mtime: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReviewCandidates {
    pub archive_extracted_pairs: Vec<ArchiveExtractedPair>,
    pub archive_extracted_reclaimable_bytes: u64,
    pub multi_version_groups: Vec<MultiVersionGroup>,
    pub multi_version_reclaimable_bytes: u64,
    pub large_installers: Vec<LargeFile>,
    pub large_installers_bytes: u64,
    pub dev_build_folders: Vec<DevBuildFolder>,
    pub dev_build_bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SystemInfo {
    pub hiberfil_bytes: u64,
    pub pagefile_bytes: u64,
    pub swapfile_bytes: u64,
    pub winsxs_bytes: u64,
    pub windows_installer_bytes: u64,
    pub windows_old_bytes: u64,
    pub virtual_disks: Vec<LargeFile>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SkippedEntry {
    pub path: String,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SkippedSummary {
    pub reason: String,
    pub count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SnapshotHeadline {
    pub safe_reclaimable_bytes: u64,
    pub cross_drive_user_dup_bytes: u64,
    pub same_drive_user_dup_bytes: u64,
    pub app_pkg_dup_bytes: u64,
    pub archive_extracted_bytes: u64,
    pub multi_version_bytes: u64,
    pub dev_build_bytes: u64,
    pub large_installers_bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScanSnapshot {
    pub generated_at: String,
    pub roots: Vec<String>,
    pub min_dup_bytes: u64,
    pub summary: SnapshotHeadline,
    pub drives: Vec<DriveSummary>,
    pub categories_by_drive: HashMap<String, Vec<CategoryStat>>,
    pub top_folders_by_drive: HashMap<String, Vec<FolderNode>>,
    pub drilldowns: HashMap<String, Vec<FolderNode>>,
    pub top_files_by_drive: HashMap<String, Vec<LargeFile>>,
    pub duplicates: DuplicateReport,
    pub safe_reclaimable: SafeReclaimable,
    pub review_candidates: ReviewCandidates,
    pub system_info: SystemInfo,
    pub skipped_summary: Vec<SkippedSummary>,
    pub skipped_samples: Vec<SkippedEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FolderChild {
    pub name: String,
    pub path: String,
    pub bytes: u64,
    pub files: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FolderEntry {
    pub path: String,
    pub drive: String,
    pub bytes: u64,
    pub files: u64,
    pub subdirs: Vec<FolderChild>,
    pub top_files: Vec<LargeFile>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FolderIndex {
    pub roots: Vec<String>,
    pub nodes: HashMap<String, FolderEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CleanupProposal {
    pub id: String,
    pub title: String,
    pub tier: String,
    pub paths: Vec<String>,
    pub keep_path: Option<String>,
    pub estimated_bytes: u64,
    pub rationale: String,
    pub command_preview: String,
    pub status: String,
    pub source: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct ScanStatus {
    pub running: bool,
    pub phase: String,
    pub current_drive: String,
    pub drive_index: usize,
    pub total_drives: usize,
    pub files_scanned: u64,
    pub bytes_scanned: u64,
    pub total_used_bytes: u64,
    pub hash_done: u64,
    pub hash_total: u64,
    pub hash_bytes_done: u64,
    pub hash_bytes_total: u64,
    pub percent: f64,
    pub elapsed_seconds: f64,
    pub message: String,
    pub last_error: Option<String>,
}

struct ProgressMeta {
    phase: String,
    current_drive: String,
    message: String,
    last_error: Option<String>,
    started_at: Option<Instant>,
    finished_elapsed: f64,
}

pub struct ScanProgress {
    running: AtomicBool,
    drive_index: AtomicUsize,
    total_drives: AtomicUsize,
    files_scanned: AtomicU64,
    bytes_scanned: AtomicU64,
    total_used_bytes: AtomicU64,
    hash_done: AtomicU64,
    hash_total: AtomicU64,
    hash_bytes_done: AtomicU64,
    hash_bytes_total: AtomicU64,
    meta: Mutex<ProgressMeta>,
}

impl Default for ScanProgress {
    fn default() -> Self {
        Self::new()
    }
}

impl ScanProgress {
    pub fn new() -> Self {
        Self {
            running: AtomicBool::new(false),
            drive_index: AtomicUsize::new(0),
            total_drives: AtomicUsize::new(0),
            files_scanned: AtomicU64::new(0),
            bytes_scanned: AtomicU64::new(0),
            total_used_bytes: AtomicU64::new(0),
            hash_done: AtomicU64::new(0),
            hash_total: AtomicU64::new(0),
            hash_bytes_done: AtomicU64::new(0),
            hash_bytes_total: AtomicU64::new(0),
            meta: Mutex::new(ProgressMeta {
                phase: "idle".to_string(),
                current_drive: String::new(),
                message: "Ready".to_string(),
                last_error: None,
                started_at: None,
                finished_elapsed: 0.0,
            }),
        }
    }

    pub fn try_start(&self, total_drives: usize, total_used_bytes: u64) -> bool {
        if self
            .running
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            return false;
        }
        self.drive_index.store(0, Ordering::Relaxed);
        self.total_drives.store(total_drives, Ordering::Relaxed);
        self.files_scanned.store(0, Ordering::Relaxed);
        self.bytes_scanned.store(0, Ordering::Relaxed);
        self.total_used_bytes.store(total_used_bytes, Ordering::Relaxed);
        self.hash_done.store(0, Ordering::Relaxed);
        self.hash_total.store(0, Ordering::Relaxed);
        self.hash_bytes_done.store(0, Ordering::Relaxed);
        self.hash_bytes_total.store(0, Ordering::Relaxed);

        let mut m = self.meta.lock();
        m.phase = "scanning".to_string();
        m.current_drive.clear();
        m.message = "Starting read-only drive scan...".to_string();
        m.last_error = None;
        m.started_at = Some(Instant::now());
        m.finished_elapsed = 0.0;
        true
    }

    pub fn set_total_used_bytes(&self, total_used_bytes: u64) {
        self.total_used_bytes.store(total_used_bytes, Ordering::Relaxed);
    }

    pub fn set_drive(&self, idx: usize, root: &str) {
        self.drive_index.store(idx, Ordering::Relaxed);
        let mut m = self.meta.lock();
        m.phase = "scanning".to_string();
        m.current_drive = root.to_string();
    }

    pub fn add_scanned(&self, files: u64, bytes: u64) {
        if files > 0 {
            self.files_scanned.fetch_add(files, Ordering::Relaxed);
        }
        if bytes > 0 {
            self.bytes_scanned.fetch_add(bytes, Ordering::Relaxed);
        }
    }

    pub fn start_partial_hash(&self, total_files: u64) {
        self.hash_done.store(0, Ordering::Relaxed);
        self.hash_total.store(total_files, Ordering::Relaxed);
        self.hash_bytes_done.store(0, Ordering::Relaxed);
        self.hash_bytes_total.store(0, Ordering::Relaxed);
        let mut m = self.meta.lock();
        m.phase = "hashing_partial".to_string();
        m.message = format!("Quick-checking {} duplicate candidates...", total_files);
    }

    pub fn inc_partial_hash(&self, files: u64) {
        if files > 0 {
            self.hash_done.fetch_add(files, Ordering::Relaxed);
        }
    }

    pub fn start_full_hash(&self, total_files: u64, total_bytes: u64) {
        self.hash_done.store(0, Ordering::Relaxed);
        self.hash_total.store(total_files, Ordering::Relaxed);
        self.hash_bytes_done.store(0, Ordering::Relaxed);
        self.hash_bytes_total.store(total_bytes, Ordering::Relaxed);
        let mut m = self.meta.lock();
        m.phase = "hashing_full".to_string();
        m.message = format!("Verifying {} exact duplicate candidates...", total_files);
    }

    pub fn inc_full_hash(&self, files: u64, bytes: u64) {
        if files > 0 {
            self.hash_done.fetch_add(files, Ordering::Relaxed);
        }
        if bytes > 0 {
            self.hash_bytes_done.fetch_add(bytes, Ordering::Relaxed);
        }
    }

    pub fn set_phase(&self, phase: &str, message: &str) {
        let mut m = self.meta.lock();
        m.phase = phase.to_string();
        m.message = message.to_string();
    }

    pub fn finish_ok(&self, message: &str) {
        let mut m = self.meta.lock();
        m.finished_elapsed = m
            .started_at
            .map(|t| (t.elapsed().as_secs_f64() * 10.0).round() / 10.0)
            .unwrap_or(0.0);
        m.started_at = None;
        m.phase = "done".to_string();
        m.message = message.to_string();
        m.last_error = None;
        self.running.store(false, Ordering::SeqCst);
    }

    pub fn finish_err(&self, err: &str) {
        let mut m = self.meta.lock();
        m.finished_elapsed = m
            .started_at
            .map(|t| (t.elapsed().as_secs_f64() * 10.0).round() / 10.0)
            .unwrap_or(0.0);
        m.started_at = None;
        m.phase = "error".to_string();
        m.message = format!("Scan failed: {}", err);
        m.last_error = Some(err.to_string());
        self.running.store(false, Ordering::SeqCst);
    }

    pub fn snapshot(&self) -> ScanStatus {
        let running = self.running.load(Ordering::SeqCst);
        let drive_index = self.drive_index.load(Ordering::Relaxed);
        let total_drives = self.total_drives.load(Ordering::Relaxed);
        let files_scanned = self.files_scanned.load(Ordering::Relaxed);
        let bytes_scanned = self.bytes_scanned.load(Ordering::Relaxed);
        let total_used_bytes = self.total_used_bytes.load(Ordering::Relaxed);
        let hash_done = self.hash_done.load(Ordering::Relaxed);
        let hash_total = self.hash_total.load(Ordering::Relaxed);
        let hash_bytes_done = self.hash_bytes_done.load(Ordering::Relaxed);
        let hash_bytes_total = self.hash_bytes_total.load(Ordering::Relaxed);

        let m = self.meta.lock();
        let phase = m.phase.clone();
        let current_drive = m.current_drive.clone();
        let last_error = m.last_error.clone();
        let elapsed_seconds = if let Some(t0) = m.started_at {
            (t0.elapsed().as_secs_f64() * 10.0).round() / 10.0
        } else {
            m.finished_elapsed
        };
        let static_msg = m.message.clone();
        drop(m);

        let percent = match phase.as_str() {
            "scanning" => {
                if total_used_bytes > 0 {
                    let frac = (bytes_scanned as f64 / total_used_bytes as f64).min(1.0);
                    (frac * 25.0).min(24.5)
                } else {
                    5.0
                }
            }
            "hashing_partial" => {
                let frac = if hash_total > 0 {
                    (hash_done as f64 / hash_total as f64).min(1.0)
                } else {
                    1.0
                };
                25.0 + frac * 15.0
            }
            "hashing_full" => {
                let frac = if hash_bytes_total > 0 {
                    (hash_bytes_done as f64 / hash_bytes_total as f64).min(1.0)
                } else if hash_total > 0 {
                    (hash_done as f64 / hash_total as f64).min(1.0)
                } else {
                    1.0
                };
                40.0 + frac * 55.0
            }
            "analyzing" => 96.0,
            "saving" => 98.5,
            "done" => 100.0,
            _ => 0.0,
        };

        let gb = |b: u64| b as f64 / (1024.0 * 1024.0 * 1024.0);
        let message = match phase.as_str() {
            "scanning" => {
                if current_drive.is_empty() {
                    static_msg
                } else {
                    format!(
                        "Scanning {} ({}/{}) — {} files ({:.2} GB)",
                        current_drive,
                        drive_index,
                        total_drives,
                        files_scanned,
                        gb(bytes_scanned)
                    )
                }
            }
            "hashing_partial" => format!(
                "Quick-checking duplicate candidates — {} / {} files",
                hash_done, hash_total
            ),
            "hashing_full" => format!(
                "Verifying exact duplicates — {} / {} files ({:.2} / {:.2} GB)",
                hash_done,
                hash_total,
                gb(hash_bytes_done),
                gb(hash_bytes_total)
            ),
            _ => static_msg,
        };

        ScanStatus {
            running,
            phase,
            current_drive,
            drive_index,
            total_drives,
            files_scanned,
            bytes_scanned,
            total_used_bytes,
            hash_done,
            hash_total,
            hash_bytes_done,
            hash_bytes_total,
            percent: (percent * 10.0).round() / 10.0,
            elapsed_seconds,
            message,
            last_error,
        }
    }
}
