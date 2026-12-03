//! Fast multi-threaded read-only Windows directory walker.

use crate::model::{DriveSummary, FileRecord, ScanProgress};
use crate::platform::{
    classify_scope, disk_usage, is_cloud_only, is_junction_or_symlink, normalize_root,
    to_win_long_path, FILE_ATTRIBUTE_REPARSE_POINT,
};
use parking_lot::{Condvar, Mutex};
use std::collections::VecDeque;
use std::fs;
use std::path::Path;
use std::time::{Instant, UNIX_EPOCH};

#[cfg(windows)]
use std::os::windows::fs::MetadataExt;

struct WorkQueue {
    dirs: VecDeque<String>,
    active_workers: usize,
    done: bool,
}

pub struct ScanOutput {
    pub drives: Vec<DriveSummary>,
    pub files: Vec<FileRecord>,
    pub skipped: Vec<(String, String)>,
}

fn mtime_secs(meta: &fs::Metadata) -> u64 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[cfg(windows)]
fn win_attrs(meta: &fs::Metadata) -> u32 {
    meta.file_attributes()
}

#[cfg(not(windows))]
fn win_attrs(_meta: &fs::Metadata) -> u32 {
    0
}

pub fn scan_roots(roots: &[String], workers: usize) -> ScanOutput {
    scan_roots_with_progress(roots, workers, None)
}

pub fn scan_roots_with_progress(
    roots: &[String],
    workers: usize,
    progress: Option<&ScanProgress>,
) -> ScanOutput {
    let worker_count = workers.max(1);
    let mut drives = Vec::with_capacity(roots.len());
    let mut all_files = Vec::new();
    let mut all_skipped = Vec::new();

    let norm_roots: Vec<(String, String, (u64, u64, u64))> = roots
        .iter()
        .map(|r| {
            let (canonical_root, drive_label) = normalize_root(r);
            let usage = disk_usage(Path::new(&canonical_root));
            (canonical_root, drive_label, usage)
        })
        .collect();

    if let Some(p) = progress {
        let total_used: u64 = norm_roots.iter().map(|(_, _, u)| u.1).sum();
        p.set_total_used_bytes(total_used);
    }

    for (idx, (canonical_root, drive_label, (total_bytes, used_bytes, free_bytes))) in
        norm_roots.into_iter().enumerate()
    {
        if let Some(p) = progress {
            p.set_drive(idx + 1, &canonical_root);
        }
        let t0 = Instant::now();

        let queue_state = Mutex::new(WorkQueue {
            dirs: VecDeque::from([canonical_root.clone()]),
            active_workers: 0,
            done: false,
        });
        let cvar = Condvar::new();

        type ScanResultSink = Mutex<(Vec<FileRecord>, Vec<(String, String)>)>;
        let results: ScanResultSink = Mutex::new((Vec::with_capacity(65_536), Vec::new()));

        std::thread::scope(|scope| {
            for _ in 0..worker_count {
                scope.spawn(|| {
                    let mut local_files = Vec::with_capacity(2048);
                    let mut local_skipped = Vec::new();
                    let mut batch_files: u64 = 0;
                    let mut batch_bytes: u64 = 0;

                    loop {
                        let current_dir = {
                            let mut q = queue_state.lock();
                            loop {
                                if let Some(dir) = q.dirs.pop_front() {
                                    q.active_workers += 1;
                                    break Some(dir);
                                }
                                if q.active_workers == 0 {
                                    q.done = true;
                                    cvar.notify_all();
                                    break None;
                                }
                                if q.done {
                                    break None;
                                }
                                cvar.wait(&mut q);
                            }
                        };

                        let Some(dir_str) = current_dir else {
                            break;
                        };

                        let scan_path = to_win_long_path(Path::new(&dir_str));
                        let mut discovered_dirs = Vec::new();

                        match fs::read_dir(&scan_path) {
                            Ok(entries) => {
                                for entry_res in entries {
                                    let entry = match entry_res {
                                        Ok(e) => e,
                                        Err(e) => {
                                            local_skipped.push((
                                                dir_str.clone(),
                                                format!("read_dir_entry: {}", e),
                                            ));
                                            continue;
                                        }
                                    };

                                    let name = entry.file_name().to_string_lossy().into_owned();
                                    let canonical_entry = if dir_str.ends_with(['\\', '/']) {
                                        format!("{}{}", dir_str, name)
                                    } else {
                                        format!("{}\\{}", dir_str, name)
                                    };
                                    let ftype = match entry.file_type() {
                                        Ok(ft) => ft,
                                        Err(e) => {
                                            local_skipped.push((
                                                canonical_entry,
                                                format!("filetype_error: {}", e.kind()),
                                            ));
                                            continue;
                                        }
                                    };

                                    if ftype.is_symlink() {
                                        let reason = if ftype.is_dir() {
                                            "junction_or_symlink"
                                        } else {
                                            "symlink_file"
                                        };
                                        local_skipped.push((canonical_entry, reason.to_string()));
                                        continue;
                                    }

                                    let meta = match entry.metadata() {
                                        Ok(m) => m,
                                        Err(e) => {
                                            local_skipped.push((
                                                canonical_entry,
                                                format!("metadata_error: {}", e.kind()),
                                            ));
                                            continue;
                                        }
                                    };

                                    let attrs = win_attrs(&meta);

                                    if ftype.is_dir() {
                                        if (attrs & FILE_ATTRIBUTE_REPARSE_POINT) != 0
                                            && is_junction_or_symlink(
                                                &to_win_long_path(Path::new(&canonical_entry)),
                                                attrs,
                                            )
                                        {
                                            local_skipped.push((
                                                canonical_entry,
                                                "junction_or_symlink".to_string(),
                                            ));
                                            continue;
                                        }
                                        discovered_dirs.push(canonical_entry);
                                    } else {
                                        let cloud = is_cloud_only(attrs);
                                        let size = if cloud { 0 } else { meta.len() };
                                        let ext = Path::new(&name)
                                            .extension()
                                            .map(|e| format!(".{}", e.to_string_lossy().to_ascii_lowercase()))
                                            .unwrap_or_default();
                                        let file_scope = classify_scope(&canonical_entry);

                                        local_files.push(FileRecord {
                                            drive: drive_label.clone(),
                                            path: canonical_entry,
                                            dir_path: dir_str.clone(),
                                            name,
                                            ext,
                                            size,
                                            mtime: mtime_secs(&meta),
                                            is_cloud_only: cloud,
                                            scope: file_scope,
                                        });
                                        batch_files += 1;
                                        batch_bytes += size;
                                        if batch_files >= 512 {
                                            if let Some(p) = progress {
                                                p.add_scanned(batch_files, batch_bytes);
                                            }
                                            batch_files = 0;
                                            batch_bytes = 0;
                                        }
                                    }
                                }
                            }
                            Err(e) => {
                                local_skipped.push((dir_str, format!("read_dir: {}", e.kind())));
                            }
                        }

                        {
                            let mut q = queue_state.lock();
                            let had_new = !discovered_dirs.is_empty();
                            for d in discovered_dirs {
                                q.dirs.push_back(d);
                            }
                            q.active_workers -= 1;
                            if q.dirs.is_empty() && q.active_workers == 0 {
                                q.done = true;
                            }
                            if had_new || q.done {
                                cvar.notify_all();
                            }
                        }

                        if local_files.len() >= 8192 || local_skipped.len() >= 256 {
                            let mut sink = results.lock();
                            sink.0.append(&mut local_files);
                            sink.1.append(&mut local_skipped);
                        }
                    }

                    if batch_files > 0 || batch_bytes > 0 {
                        if let Some(p) = progress {
                            p.add_scanned(batch_files, batch_bytes);
                        }
                    }
                    if !local_files.is_empty() || !local_skipped.is_empty() {
                        let mut sink = results.lock();
                        sink.0.append(&mut local_files);
                        sink.1.append(&mut local_skipped);
                    }
                });
            }
        });

        let (mut files, mut skipped) = results.into_inner();
        let scanned_files = files.len() as u64;
        let scanned_bytes: u64 = files.iter().map(|f| f.size).sum();
        let skipped_errors = skipped
            .iter()
            .filter(|(_, reason)| reason != "junction_or_symlink")
            .count() as u64;
        let elapsed = (t0.elapsed().as_secs_f64() * 100.0).round() / 100.0;

        drives.push(DriveSummary {
            root: canonical_root,
            drive_label,
            total_bytes,
            used_bytes,
            free_bytes,
            scanned_files,
            scanned_bytes,
            skipped_errors,
            scan_seconds: elapsed,
        });

        all_files.append(&mut files);
        all_skipped.append(&mut skipped);
    }

    ScanOutput {
        drives,
        files: all_files,
        skipped: all_skipped,
    }
}
