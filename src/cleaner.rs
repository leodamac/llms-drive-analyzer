//! Native Windows safe cleaner: safety blocklist, SHFileOperationW Recycle Bin,
//! optional permanent delete, Explorer reveal, and live cleanup progress tracking.

use crate::model::CleanupProposal;
use crate::platform::{strip_win_long_path, to_win_long_path};
use crate::proposals::update_status;
use parking_lot::Mutex;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;

#[derive(Debug, Clone)]
pub struct CleanPathResult {
    pub path: String,
    pub status: String, // "recycled" | "deleted" | "missing" | "blocked" | "failed"
    pub bytes: u64,
    pub detail: String,
}

#[derive(Debug, Clone, Default)]
pub struct CleanProgressState {
    pub running: bool,
    pub finished: bool,
    pub done: usize,
    pub total: usize,
    pub current_path: String,
    pub reclaimed_bytes: u64,
    pub succeeded: usize,
    pub skipped_missing: usize,
    pub failed: usize,
    pub results: Vec<CleanPathResult>,
}

pub type SharedCleanProgress = Arc<Mutex<CleanProgressState>>;

/// Hard safety blocklist that rejects OS/system/root paths even if passed to cleaner.
pub fn validate_path_safe(raw_path: &str) -> Result<(), String> {
    let stripped = strip_win_long_path(raw_path);
    let norm = stripped.replace('/', "\\");
    let trimmed = norm.trim().trim_end_matches('\\');
    if trimmed.is_empty() {
        return Err("Empty path".to_string());
    }
    let low = trimmed.to_ascii_lowercase();

    // Block drive roots like "C:" or "C:\"
    if low.len() <= 2 && low.ends_with(':') {
        return Err(format!("Blocked: cannot clean drive root '{}'", trimmed));
    }

    // Block protected OS/system directories and files
    let exact_protected = [
        r"c:\windows",
        r"c:\program files",
        r"c:\program files (x86)",
        r"c:\programdata",
        r"c:\users",
        r"c:\recovery",
        r"d:\recovery",
        r"c:\pagefile.sys",
        r"c:\hiberfil.sys",
        r"c:\swapfile.sys",
    ];
    if exact_protected.iter().any(|p| low == *p) {
        return Err(format!("Blocked: protected system/root path '{}'", trimmed));
    }
    if let Ok(profile) = std::env::var("USERPROFILE") {
        let prof_low = strip_win_long_path(&profile)
            .replace('/', "\\")
            .trim_end_matches('\\')
            .to_ascii_lowercase();
        if !prof_low.is_empty() && low == prof_low {
            return Err(format!("Blocked: protected user profile root '{}'", trimmed));
        }
    }

    if low.starts_with(r"c:\windows\")
        && !low.starts_with(r"c:\windows\temp\")
        && !low.starts_with(r"c:\windows\softwaredistribution\download")
        && !low.starts_with(r"c:\windows\deliveryoptimization")
        && !low.starts_with(r"c:\windows\logs\cbs")
    {
        return Err(format!("Blocked: protected Windows OS path '{}'", trimmed));
    }

    if low.contains(r"\system volume information") || low.contains(r"\$recycle.bin") {
        return Err(format!("Blocked: protected volume metadata '{}'", trimmed));
    }

    Ok(())
}

fn measure_path_bytes(path: &Path) -> u64 {
    let long = to_win_long_path(path);
    let Ok(meta) = fs::symlink_metadata(&long) else {
        return 0;
    };
    if meta.file_type().is_symlink() {
        return 0;
    }
    if meta.is_file() {
        return meta.len();
    }
    if meta.is_dir() {
        let mut sum = 0u64;
        if let Ok(entries) = fs::read_dir(&long) {
            for ent in entries.flatten() {
                sum = sum.saturating_add(measure_path_bytes(&ent.path()));
            }
        }
        return sum;
    }
    0
}

#[cfg(windows)]
mod win_recycle {
    use crate::platform::strip_win_long_path;
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use std::ptr;

    const FO_DELETE: u32 = 3;
    const FOF_SILENT: u16 = 0x0004;
    const FOF_NOCONFIRMATION: u16 = 0x0010;
    const FOF_ALLOWUNDO: u16 = 0x0040;
    const FOF_NOERRORUI: u16 = 0x0400;

    #[repr(C)]
    #[allow(non_snake_case, clippy::upper_case_acronyms)]
    struct SHFILEOPSTRUCTW {
        hwnd: isize,
        wFunc: u32,
        pFrom: *const u16,
        pTo: *const u16,
        fFlags: u16,
        fAnyOperationsAborted: i32,
        hNameMappings: *mut std::ffi::c_void,
        lpszProgressTitle: *const u16,
    }

    #[link(name = "shell32")]
    extern "system" {
        fn SHFileOperationW(lpFileOp: *mut SHFILEOPSTRUCTW) -> i32;
    }

    pub fn send_to_recycle_bin(raw_path: &str) -> Result<(), String> {
        let clean = strip_win_long_path(raw_path)
            .replace('/', "\\")
            .trim_end_matches('\\')
            .to_string();
        let mut wide: Vec<u16> = OsStr::new(&clean).encode_wide().collect();
        wide.push(0);
        wide.push(0); // double-null terminated

        let mut op = SHFILEOPSTRUCTW {
            hwnd: 0,
            wFunc: FO_DELETE,
            pFrom: wide.as_ptr(),
            pTo: ptr::null(),
            fFlags: FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_SILENT | FOF_NOERRORUI,
            fAnyOperationsAborted: 0,
            hNameMappings: ptr::null_mut(),
            lpszProgressTitle: ptr::null(),
        };

        let rc = unsafe { SHFileOperationW(&mut op as *mut SHFILEOPSTRUCTW) };
        if rc == 0 && op.fAnyOperationsAborted == 0 {
            Ok(())
        } else {
            Err(format!(
                "SHFileOperationW failed (code=0x{:X}, aborted={}). If file exceeds Recycle Bin limit, choose Permanent Delete.",
                rc, op.fAnyOperationsAborted
            ))
        }
    }
}

#[cfg(not(windows))]
mod win_recycle {
    pub fn send_to_recycle_bin(_raw_path: &str) -> Result<(), String> {
        Err("Recycle Bin is only supported on Windows".to_string())
    }
}

/// Move a file or folder safely to the Windows Recycle Bin.
pub fn move_to_recycle_bin(path: &str) -> Result<(), String> {
    validate_path_safe(path)?;
    win_recycle::send_to_recycle_bin(path)
}

/// Permanently delete a file or folder (only when user explicitly confirms permanent delete).
pub fn permanent_delete(path: &str) -> Result<(), String> {
    validate_path_safe(path)?;
    let long = to_win_long_path(Path::new(path));
    let meta = fs::symlink_metadata(&long).map_err(|e| format!("Stat failed: {}", e))?;
    if meta.file_type().is_symlink() {
        return Err("Refusing to follow symlink/junction during delete".to_string());
    }
    if meta.is_dir() {
        fs::remove_dir_all(&long).map_err(|e| format!("remove_dir_all failed: {}", e))
    } else {
        fs::remove_file(&long).map_err(|e| format!("remove_file failed: {}", e))
    }
}

/// Open a file or folder in Windows Explorer.
pub fn reveal_in_explorer(raw_path: &str) {
    let clean = strip_win_long_path(raw_path).replace('/', "\\");
    let p = Path::new(&clean);
    if p.is_dir() {
        let _ = Command::new("explorer.exe").arg(&clean).spawn();
    } else if p.exists() {
        let _ = Command::new("explorer.exe")
            .arg(format!("/select,{}", clean))
            .spawn();
    } else if let Some(parent) = p.parent() {
        let _ = Command::new("explorer.exe").arg(parent).spawn();
    }
}

/// Execute the selected proposals in a background thread with live progress updates.
pub fn execute_proposals_bg(
    data_dir: PathBuf,
    proposals: Vec<CleanupProposal>,
    permanent: bool,
    progress: SharedCleanProgress,
) {
    let total_paths: usize = proposals.iter().map(|p| p.paths.len()).sum();
    {
        let mut st = progress.lock();
        if st.running {
            return;
        }
        *st = CleanProgressState {
            running: true,
            finished: false,
            done: 0,
            total: total_paths,
            current_path: String::new(),
            reclaimed_bytes: 0,
            succeeded: 0,
            skipped_missing: 0,
            failed: 0,
            results: Vec::with_capacity(total_paths),
        };
    }

    std::thread::spawn(move || {
        for prop in &proposals {
            let mut prop_had_failure = false;
            for raw_path in &prop.paths {
                {
                    let mut st = progress.lock();
                    st.current_path = raw_path.clone();
                }

                if let Err(err) = validate_path_safe(raw_path) {
                    let mut st = progress.lock();
                    st.done += 1;
                    st.failed += 1;
                    st.results.push(CleanPathResult {
                        path: raw_path.clone(),
                        status: "blocked".to_string(),
                        bytes: 0,
                        detail: err,
                    });
                    prop_had_failure = true;
                    continue;
                }

                let p = Path::new(raw_path);
                let long = to_win_long_path(p);
                if !long.exists() {
                    let mut st = progress.lock();
                    st.done += 1;
                    st.skipped_missing += 1;
                    st.results.push(CleanPathResult {
                        path: raw_path.clone(),
                        status: "missing".to_string(),
                        bytes: 0,
                        detail: "Already removed or missing".to_string(),
                    });
                    continue;
                }

                let bytes = measure_path_bytes(p);
                let op_res = if permanent {
                    permanent_delete(raw_path)
                } else {
                    move_to_recycle_bin(raw_path)
                };

                let mut st = progress.lock();
                st.done += 1;
                match op_res {
                    Ok(()) => {
                        st.succeeded += 1;
                        st.reclaimed_bytes = st.reclaimed_bytes.saturating_add(bytes);
                        st.results.push(CleanPathResult {
                            path: raw_path.clone(),
                            status: if permanent {
                                "deleted".to_string()
                            } else {
                                "recycled".to_string()
                            },
                            bytes,
                            detail: if permanent {
                                "Permanently deleted".to_string()
                            } else {
                                "Moved to Recycle Bin".to_string()
                            },
                        });
                    }
                    Err(e) => {
                        st.failed += 1;
                        st.results.push(CleanPathResult {
                            path: raw_path.clone(),
                            status: "failed".to_string(),
                            bytes: 0,
                            detail: e,
                        });
                        prop_had_failure = true;
                    }
                }
            }

            if !prop_had_failure {
                let _ = update_status(&data_dir, &prop.id, "executed");
            }
        }

        let mut st = progress.lock();
        st.running = false;
        st.finished = true;
        st.current_path.clear();
    });
}
