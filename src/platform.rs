//! Platform-specific Windows FFI and path helpers (strictly read-only).

use std::path::{Path, PathBuf};

pub const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0000_0400;
pub const FILE_ATTRIBUTE_OFFLINE: u32 = 0x0000_1000;
pub const FILE_ATTRIBUTE_RECALL_ON_OPEN: u32 = 0x0004_0000;
pub const FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS: u32 = 0x0040_0000;
pub const CLOUD_ONLY_MASK: u32 =
    FILE_ATTRIBUTE_OFFLINE | FILE_ATTRIBUTE_RECALL_ON_OPEN | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS;

pub const IO_REPARSE_TAG_MOUNT_POINT: u32 = 0xA000_0003;
pub const IO_REPARSE_TAG_SYMLINK: u32 = 0xA000_000C;

/// Return `true` if Windows file attributes mark a cloud-only placeholder (OneDrive Files On-Demand).
#[inline]
pub fn is_cloud_only(attrs: u32) -> bool {
    (attrs & CLOUD_ONLY_MASK) != 0
}

/// Normalize away any `\\?\` prefix for display and indexing.
pub fn strip_win_long_path(path: &str) -> String {
    if let Some(rest) = path.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{}", rest)
    } else if let Some(rest) = path.strip_prefix(r"\\?\") {
        rest.to_string()
    } else {
        path.to_string()
    }
}

/// Prepend `\\?\` when a Windows path approaches MAX_PATH.
pub fn to_win_long_path(path: &Path) -> PathBuf {
    #[cfg(windows)]
    {
        let s = path.to_string_lossy();
        if s.starts_with(r"\\?\") || s.len() < 240 {
            return path.to_path_buf();
        }
        if let Some(rest) = s.strip_prefix(r"\\") {
            return PathBuf::from(format!(r"\\?\UNC\{}", rest));
        }
        PathBuf::from(format!(r"\\?\{}", s))
    }
    #[cfg(not(windows))]
    {
        path.to_path_buf()
    }
}

/// Normalize a scan root into `(canonical_root, drive_label)`.
pub fn normalize_root(root: &str) -> (String, String) {
    let abs = std::fs::canonicalize(root)
        .map(|p| strip_win_long_path(&p.to_string_lossy()))
        .unwrap_or_else(|_| strip_win_long_path(root));

    let trimmed = abs.trim_end_matches(['\\', '/']);
    if trimmed.len() == 2 && trimmed.as_bytes()[1] == b':' {
        let upper = trimmed.to_ascii_uppercase();
        (format!(r"{}\", upper), upper)
    } else {
        (trimmed.to_string(), trimmed.to_string())
    }
}

/// Classify path scope into `os_system`, `app_or_pkg`, or `user_data`.
pub fn classify_scope(canonical_path: &str) -> &'static str {
    let norm = canonical_path.replace('/', "\\").to_ascii_lowercase();
    let tail = if norm.len() >= 2 && norm.as_bytes()[1] == b':' {
        &norm[2..]
    } else {
        &norm[..]
    };
    let parts: Vec<&str> = tail.split('\\').filter(|s| !s.is_empty()).collect();
    if parts.is_empty() {
        return "user_data";
    }

    let first = parts[0];
    if matches!(
        first,
        "windows" | "system volume information" | "$recycle.bin" | "recovery"
    ) {
        return "os_system";
    }
    if parts.len() >= 2 && first == "program files" && parts[1] == "windowsapps" {
        return "os_system";
    }
    if parts.len() >= 2 && first == "programdata" && parts[1] == "package cache" {
        return "os_system";
    }

    if matches!(first, "program files" | "program files (x86)" | "programdata") {
        return "app_or_pkg";
    }
    if parts.len() > 1
        && parts[..parts.len() - 1].iter().any(|seg| {
            matches!(
                *seg,
                "node_modules" | ".git" | ".venv" | "venv" | "site-packages" | "__pycache__" | "winsxs"
            )
        })
    {
        return "app_or_pkg";
    }

    "user_data"
}

#[cfg(windows)]
mod win_ffi {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use std::path::Path;

    #[repr(C)]
    #[allow(non_snake_case)]
    struct WIN32_FIND_DATAW {
        dwFileAttributes: u32,
        ftCreationTime: [u32; 2],
        ftLastAccessTime: [u32; 2],
        ftLastWriteTime: [u32; 2],
        nFileSizeHigh: u32,
        nFileSizeLow: u32,
        dwReserved0: u32,
        dwReserved1: u32,
        cFileName: [u16; 260],
        cAlternateFileName: [u16; 14],
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn GetDiskFreeSpaceExW(
            lpDirectoryName: *const u16,
            lpFreeBytesAvailableToCaller: *mut u64,
            lpTotalNumberOfBytes: *mut u64,
            lpTotalNumberOfFreeBytes: *mut u64,
        ) -> i32;

        fn FindFirstFileW(lpFileName: *const u16, lpFindFileData: *mut WIN32_FIND_DATAW) -> isize;
        fn FindClose(hFindFile: isize) -> i32;
    }

    fn to_wide(s: &OsStr) -> Vec<u16> {
        s.encode_wide().chain(std::iter::once(0)).collect()
    }

    pub fn disk_usage(root: &Path) -> (u64, u64, u64) {
        let wide = to_wide(root.as_os_str());
        let mut avail: u64 = 0;
        let mut total: u64 = 0;
        let mut free: u64 = 0;
        let ok = unsafe {
            GetDiskFreeSpaceExW(
                wide.as_ptr(),
                &mut avail as *mut u64,
                &mut total as *mut u64,
                &mut free as *mut u64,
            )
        };
        if ok != 0 {
            let used = total.saturating_sub(free);
            (total, used, free)
        } else {
            (0, 0, 0)
        }
    }

    pub fn is_junction_or_symlink(path: &Path, attrs: u32) -> bool {
        if (attrs & super::FILE_ATTRIBUTE_REPARSE_POINT) == 0 {
            return false;
        }
        let s = path.to_string_lossy();
        let trimmed = s.trim_end_matches(['\\', '/']);
        if trimmed.len() <= 2 && trimmed.ends_with(':') {
            return false;
        }
        let wide = to_wide(OsStr::new(trimmed));
        let mut data: WIN32_FIND_DATAW = unsafe { std::mem::zeroed() };
        let handle = unsafe { FindFirstFileW(wide.as_ptr(), &mut data as *mut WIN32_FIND_DATAW) };
        if handle == -1 {
            // Safer to skip if we cannot inspect a reparse point
            return true;
        }
        unsafe {
            FindClose(handle);
        }
        matches!(
            data.dwReserved0,
            super::IO_REPARSE_TAG_MOUNT_POINT | super::IO_REPARSE_TAG_SYMLINK
        )
    }
}

#[cfg(not(windows))]
mod win_ffi {
    use std::path::Path;

    pub fn disk_usage(_root: &Path) -> (u64, u64, u64) {
        (0, 0, 0)
    }

    pub fn is_junction_or_symlink(path: &Path, _attrs: u32) -> bool {
        std::fs::symlink_metadata(path)
            .map(|m| m.file_type().is_symlink())
            .unwrap_or(false)
    }
}

pub use win_ffi::{disk_usage, is_junction_or_symlink};

/// Format current local/UTC epoch timestamp as `YYYY-MM-DDTHH:MM:SSZ` without extra crates.
pub fn iso_now_utc() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    format_unix_ts(secs)
}

pub fn format_unix_ts(secs: u64) -> String {
    // Civil date from days since 1970-01-01 (Howard Hinnant algorithm)
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let hh = rem / 3600;
    let mm = (rem % 3600) / 60;
    let ss = rem % 60;

    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = mp + if mp < 10 { 3 } else { -9 };
    let year = y + if m <= 2 { 1 } else { 0 };
    format!("{:04}-{:02}-{:02}T{:02}:{:02}:{:02}Z", year, m, d, hh, mm, ss)
}
