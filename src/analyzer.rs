//! Space rollup, FolderIndex construction, reclaimable heuristics, and Markdown report generation.

use crate::duplicates::compute_duplicate_report_with_progress;
use crate::model::*;
use crate::platform::iso_now_utc;
use crate::proposals::{default_command_preview, next_proposal_id};
use crate::scanner::ScanOutput;
use anyhow::Result;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;

pub fn fmt_bytes(bytes: u64) -> String {
    let mut val = bytes as f64;
    for unit in ["B", "KB", "MB", "GB", "TB"] {
        if val < 1024.0 || unit == "TB" {
            return if unit == "B" {
                format!("{} B", bytes)
            } else {
                format!("{:.2} {}", val, unit)
            };
        }
        val /= 1024.0;
    }
    format!("{:.2} TB", val)
}

fn path_depth(p: &str) -> usize {
    let norm = p.replace('/', "\\");
    let norm = norm.trim_end_matches('\\');
    let tail = if norm.len() >= 2 && norm.as_bytes()[1] == b':' {
        &norm[2..]
    } else {
        norm
    };
    tail.split('\\').filter(|s| !s.is_empty()).count()
}

fn parent_dir(p: &str) -> Option<String> {
    let norm = p.replace('/', "\\");
    let trimmed = norm.trim_end_matches('\\');
    if trimmed.len() <= 2 && trimmed.ends_with(':') {
        return None;
    }
    let idx = trimmed.rfind('\\')?;
    let parent = &trimmed[..idx];
    if parent.len() == 2 && parent.ends_with(':') {
        Some(format!("{}\\", parent))
    } else if parent.is_empty() {
        None
    } else {
        Some(parent.to_string())
    }
}

fn parent_chain(dir_path: &str) -> Vec<String> {
    let norm = dir_path.replace('/', "\\");
    let trimmed = norm.trim_end_matches('\\');
    let (drive, tail) = if trimmed.len() >= 2 && trimmed.as_bytes()[1] == b':' {
        (&trimmed[..2], &trimmed[2..])
    } else {
        ("", trimmed)
    };
    let mut chain = Vec::new();
    if !drive.is_empty() {
        chain.push(format!("{}\\", drive));
    }
    let mut cur = drive.to_string();
    for part in tail.split('\\').filter(|s| !s.is_empty()) {
        if cur.is_empty() {
            cur = part.to_string();
        } else {
            cur = format!("{}\\{}", cur, part);
        }
        chain.push(cur.clone());
    }
    chain
}

fn classify_category(path_lower: &str, ext: &str, scope: &str) -> &'static str {
    if scope == "os_system"
        || matches!(ext, ".sys" | ".vhdx" | ".vhd" | ".vmdk" | ".dmp" | ".etl" | ".evtx")
    {
        return "System / Virtual Memory";
    }
    if matches!(ext, ".safetensors" | ".ckpt" | ".pt" | ".pth" | ".gguf" | ".onnx")
        || (ext == ".bin"
            && ["model", "models", "checkpoint", "comfyui", "huggingface", "loras", "llm"]
                .iter()
                .any(|h| path_lower.contains(h)))
    {
        return "AI Models / Checkpoints";
    }
    if matches!(
        ext,
        ".iso"
            | ".nsp"
            | ".xci"
            | ".nsz"
            | ".cia"
            | ".3ds"
            | ".wux"
            | ".rvz"
            | ".gcz"
            | ".cso"
            | ".chd"
            | ".pkg"
            | ".vpk"
            | ".wad"
            | ".pak"
            | ".ucas"
            | ".utoc"
            | ".cas"
            | ".sb"
            | ".bpk"
            | ".nup"
            | ".rpf"
            | ".starpak"
            | ".rmdp"
    ) || (path_lower.contains("\\games\\")
        && matches!(ext, ".bin" | ".dat" | ".arc" | ".bf"))
    {
        return "Games / ROMs / ISOs";
    }
    if matches!(
        ext,
        ".mp4"
            | ".mkv"
            | ".avi"
            | ".mov"
            | ".wmv"
            | ".webm"
            | ".flv"
            | ".m4v"
            | ".ts"
            | ".mp3"
            | ".flac"
            | ".wav"
            | ".aac"
            | ".ogg"
            | ".m4a"
            | ".opus"
            | ".bfstm"
    ) {
        return "Video / Audio";
    }
    if matches!(
        ext,
        ".zip"
            | ".rar"
            | ".7z"
            | ".tar"
            | ".gz"
            | ".tgz"
            | ".xz"
            | ".bz2"
            | ".exe"
            | ".msi"
            | ".msix"
            | ".msixbundle"
            | ".cab"
    ) {
        return "Archives / Installers";
    }
    if matches!(
        ext,
        ".py"
            | ".js"
            | ".ts"
            | ".tsx"
            | ".jsx"
            | ".rs"
            | ".go"
            | ".java"
            | ".c"
            | ".cpp"
            | ".h"
            | ".hpp"
            | ".cs"
            | ".json"
            | ".yaml"
            | ".yml"
            | ".toml"
            | ".lock"
            | ".rlib"
            | ".jar"
            | ".whl"
            | ".nupkg"
            | ".pdb"
            | ".lib"
            | ".a"
            | ".o"
            | ".obj"
            | ".pyc"
            | ".dll"
            | ".so"
    ) {
        return "Dev / Packages / Code";
    }
    if matches!(
        ext,
        ".png"
            | ".jpg"
            | ".jpeg"
            | ".webp"
            | ".gif"
            | ".bmp"
            | ".tiff"
            | ".tif"
            | ".psd"
            | ".clip"
            | ".svg"
            | ".raw"
            | ".cr2"
            | ".nef"
            | ".arw"
            | ".dng"
            | ".heic"
    ) {
        return "Images / Design";
    }
    if matches!(
        ext,
        ".pdf"
            | ".docx"
            | ".doc"
            | ".xlsx"
            | ".xls"
            | ".pptx"
            | ".ppt"
            | ".txt"
            | ".md"
            | ".csv"
            | ".parquet"
            | ".sqlite"
            | ".db"
            | ".accdb"
            | ".epub"
    ) {
        return "Documents / Data";
    }
    "Other"
}

fn safe_cache_bucket(path_lower: &str, name_lower: &str, size: u64, scope: &str) -> Option<&'static str> {
    if path_lower.contains("\\$recycle.bin\\") {
        return Some("Recycle Bin");
    }
    if path_lower.contains("\\windows\\softwaredistribution\\download\\")
        || path_lower.contains("\\windows\\deliveryoptimization\\")
    {
        return Some("Windows Update & Delivery Cache");
    }
    if path_lower.contains("\\google\\drivefs\\") && path_lower.contains("\\content_cache\\") {
        return Some("Cloud Drive Caches (Google DriveFS)");
    }
    if path_lower.contains("\\windows\\temp\\")
        || path_lower.contains("\\appdata\\local\\temp\\")
        || path_lower.contains("\\appdata\\local\\crashdumps\\")
        || ((name_lower.ends_with(".dmp")
            || (name_lower.ends_with(".log") && size >= 50 * 1024 * 1024))
            && !path_lower.contains("\\windows\\winsxs\\"))
    {
        return Some("Temp & Crash Dumps");
    }
    if path_lower.contains("\\nvidia\\dxcache\\")
        || path_lower.contains("\\nvidia\\glcache\\")
        || path_lower.contains("\\nvidia corporation\\nv_cache\\")
        || path_lower.contains("\\d3dscache\\")
        || path_lower.contains("\\amd\\dxcache\\")
        || path_lower.contains("\\amd\\glcache\\")
        || path_lower.contains("\\scarlettcache\\")
        || path_lower.contains("\\shadercache\\")
    {
        return Some("GPU / Shader Caches");
    }
    let is_browser = [
        "\\google\\chrome\\user data\\",
        "\\microsoft\\edge\\user data\\",
        "\\bravesoftware\\brave-browser\\user data\\",
        "\\mozilla\\firefox\\profiles\\",
        "\\opera software\\",
        "\\vivaldi\\user data\\",
    ]
    .iter()
    .any(|b| path_lower.contains(b));
    if is_browser
        && [
            "\\cache\\cache_data\\",
            "\\code cache\\",
            "\\gpucache\\",
            "\\cache2\\entries\\",
            "\\mediacache\\",
        ]
        .iter()
        .any(|c| path_lower.contains(c))
    {
        return Some("Browser Caches");
    }
    if scope != "os_system"
        && [
            "\\pip\\cache\\",
            "\\npm-cache\\",
            "\\_npx\\",
            "\\pnpm\\store\\",
            "\\pnpm-store\\",
            "\\yarn\\cache\\",
            "\\.cargo\\registry\\",
            "\\.nuget\\packages\\",
            "\\.gradle\\caches\\",
            "\\.m2\\repository\\",
            "\\uv\\cache\\",
            "\\ms-playwright\\",
            "\\.cache\\huggingface\\",
            "\\.cache\\torch\\",
            "\\.cache\\pip\\",
            "\\go\\pkg\\mod\\",
        ]
        .iter()
        .any(|p| path_lower.contains(p))
    {
        return Some("Dev & Package Manager Caches");
    }
    None
}

fn cache_group_root(path: &str, bucket: &str) -> String {
    let norm = path.replace('/', "\\");
    let low = norm.to_ascii_lowercase();
    let markers: &[&str] = match bucket {
        "Recycle Bin" => &["$recycle.bin"],
        "Windows Update & Delivery Cache" => &["softwaredistribution\\download", "deliveryoptimization"],
        "Cloud Drive Caches (Google DriveFS)" => &["content_cache"],
        "Temp & Crash Dumps" => &["windows\\temp", "appdata\\local\\temp", "appdata\\local\\crashdumps"],
        "GPU / Shader Caches" => &[
            "nvidia\\dxcache",
            "nvidia\\glcache",
            "nvidia corporation\\nv_cache",
            "d3dscache",
            "amd\\dxcache",
            "amd\\glcache",
            "scarlettcache",
            "shadercache",
        ],
        "Browser Caches" => &["cache\\cache_data", "code cache", "gpucache", "cache2\\entries", "mediacache"],
        "Dev & Package Manager Caches" => &[
            "pip\\cache",
            "npm-cache",
            "_npx",
            "pnpm\\store",
            "pnpm-store",
            "yarn\\cache",
            ".cargo\\registry",
            ".nuget\\packages",
            ".gradle\\caches",
            ".m2\\repository",
            "uv\\cache",
            "ms-playwright",
            ".cache\\huggingface",
            ".cache\\torch",
            ".cache\\pip",
            "go\\pkg\\mod",
        ],
        _ => &[],
    };
    for m in markers {
        if let Some(idx) = low.find(m) {
            return norm[..idx + m.len()].to_string();
        }
    }
    parent_dir(&norm).unwrap_or(norm)
}

fn is_version_token(tok: &str) -> bool {
    let t = tok.strip_prefix(['v', 'V']).unwrap_or(tok);
    if !t.contains('.') && !t.contains('-') {
        return false;
    }
    let parts: Vec<&str> = t.split(['.', '-']).collect();
    parts.len() >= 2 && parts.iter().all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()))
}

pub fn version_tuple(vsig: &str) -> Vec<u32> {
    let mut nums = Vec::new();
    let mut cur = String::new();
    for ch in vsig.chars() {
        if ch.is_ascii_digit() {
            cur.push(ch);
        } else if !cur.is_empty() {
            if let Ok(n) = cur.parse::<u32>() {
                nums.push(n);
            }
            cur.clear();
        }
    }
    if !cur.is_empty() {
        if let Ok(n) = cur.parse::<u32>() {
            nums.push(n);
        }
    }
    if nums.is_empty() {
        nums.push(0);
    }
    nums
}

pub fn normalize_product_name(raw: &str) -> (String, String) {
    let mut stem = raw.to_string();
    let low = stem.to_ascii_lowercase();
    for ext in [".tar.gz", ".zip", ".rar", ".7z", ".exe", ".msi", ".msix", ".iso", ".tar", ".tgz"] {
        if low.ends_with(ext) {
            stem.truncate(stem.len() - ext.len());
            break;
        }
    }

    let mut versions = Vec::new();
    let mut words = Vec::new();

    for chunk in stem.split(|c: char| c.is_whitespace() || matches!(c, '_' | '(' | ')' | '[' | ']')) {
        if chunk.is_empty() {
            continue;
        }
        if is_version_token(chunk) {
            versions.push(chunk.to_string());
            continue;
        }
        let sub_tokens = split_preserving_versions(chunk);
        for st in sub_tokens {
            if is_version_token(&st) {
                versions.push(st);
            } else {
                let lw = st.to_ascii_lowercase();
                if !matches!(
                    lw.as_str(),
                    "" | "x64"
                        | "x86"
                        | "amd64"
                        | "win64"
                        | "win32"
                        | "windows"
                        | "multilingual"
                        | "setup"
                        | "installer"
                        | "portable"
                        | "repack"
                        | "final"
                        | "full"
                        | "ce"
                        | "master"
                        | "release"
                ) {
                    words.push(lw);
                }
            }
        }
    }

    (words.join(" "), versions.join(", "))
}

fn split_preserving_versions(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    for dash_part in s.split('-') {
        if dash_part.is_empty() {
            continue;
        }
        if is_version_token(dash_part) {
            out.push(dash_part.to_string());
            continue;
        }
        let dot_parts: Vec<&str> = dash_part.split('.').filter(|p| !p.is_empty()).collect();
        let mut i = 0;
        while i < dot_parts.len() {
            let p = dot_parts[i];
            let digits_only = p.strip_prefix(['v', 'V']).unwrap_or(p);
            let starts_ver = !digits_only.is_empty() && digits_only.chars().all(|c| c.is_ascii_digit());
            if starts_ver && i + 1 < dot_parts.len() && dot_parts[i + 1].chars().all(|c| c.is_ascii_digit()) {
                let mut ver = p.to_string();
                i += 1;
                while i < dot_parts.len() && dot_parts[i].chars().all(|c| c.is_ascii_digit()) {
                    ver.push('.');
                    ver.push_str(dot_parts[i]);
                    i += 1;
                }
                out.push(ver);
            } else {
                out.push(p.to_string());
                i += 1;
            }
        }
    }
    out
}

fn tokenize_name(s: &str) -> HashSet<String> {
    s.split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|t| t.len() >= 2)
        .map(|t| t.to_ascii_lowercase())
        .collect()
}

pub fn build_snapshot_and_index(
    scan: &ScanOutput,
    min_dup_bytes: u64,
    hash_workers: usize,
) -> (ScanSnapshot, FolderIndex) {
    build_snapshot_and_index_with_progress(scan, min_dup_bytes, hash_workers, None)
}

pub fn build_snapshot_and_index_with_progress(
    scan: &ScanOutput,
    min_dup_bytes: u64,
    hash_workers: usize,
    progress: Option<&ScanProgress>,
) -> (ScanSnapshot, FolderIndex) {
    let duplicates =
        compute_duplicate_report_with_progress(&scan.files, min_dup_bytes, hash_workers, progress);
    if let Some(p) = progress {
        p.set_phase(
            "analyzing",
            "Building folder index and running cleanup heuristics...",
        );
    }

    let mut dir_direct: HashMap<String, (String, u64, u64, u64)> = HashMap::new();
    let mut direct_files_by_dir: HashMap<String, Vec<LargeFile>> = HashMap::new();

    for f in &scan.files {
        let e = dir_direct
            .entry(f.dir_path.clone())
            .or_insert_with(|| (f.drive.clone(), 0, 0, 0));
        e.1 += f.size;
        e.2 += 1;
        if f.mtime > e.3 {
            e.3 = f.mtime;
        }
        if !f.is_cloud_only && f.size >= 1024 * 1024 {
            direct_files_by_dir
                .entry(f.dir_path.to_ascii_lowercase())
                .or_default()
                .push(LargeFile {
                    path: f.path.clone(),
                    name: f.name.clone(),
                    ext: f.ext.clone(),
                    size: f.size,
                    scope: f.scope.to_string(),
                    mtime: f.mtime,
                });
        }
    }

    let mut folder_map: HashMap<String, FolderNode> = HashMap::new();
    for (dpath, (drive, bytes, cnt, max_mt)) in &dir_direct {
        for anc in parent_chain(dpath) {
            let entry = folder_map.entry(anc.clone()).or_insert_with(|| FolderNode {
                path: anc.clone(),
                drive: drive.clone(),
                bytes: 0,
                files: 0,
                depth: path_depth(&anc),
                max_mtime: 0,
            });
            entry.bytes += *bytes;
            entry.files += *cnt;
            if *max_mt > entry.max_mtime {
                entry.max_mtime = *max_mt;
            }
        }
    }

    // Build FolderIndex (dirs >= 5 MB or depth <= 2 relative to root)
    let mut children_by_parent_low: HashMap<String, Vec<FolderChild>> = HashMap::new();
    for fnode in folder_map.values() {
        if fnode.depth >= 1 {
            if let Some(par) = parent_dir(&fnode.path) {
                let name = fnode
                    .path
                    .trim_end_matches('\\')
                    .rsplit('\\')
                    .next()
                    .unwrap_or(&fnode.path)
                    .to_string();
                children_by_parent_low
                    .entry(par.to_ascii_lowercase())
                    .or_default()
                    .push(FolderChild {
                        name,
                        path: fnode.path.clone(),
                        bytes: fnode.bytes,
                        files: fnode.files,
                    });
            }
        }
    }

    let mut index_nodes: HashMap<String, FolderEntry> = HashMap::new();
    for fnode in folder_map.values() {
        let is_root = scan.drives.iter().any(|d| d.root.eq_ignore_ascii_case(&fnode.path));
        if !is_root && fnode.depth > 2 && fnode.bytes < 5 * 1024 * 1024 {
            continue;
        }
        let key = fnode.path.to_ascii_lowercase();
        let mut subdirs = children_by_parent_low.remove(&key).unwrap_or_default();
        subdirs.sort_by_key(|a| std::cmp::Reverse(a.bytes));
        subdirs.truncate(40);

        let mut top_files = direct_files_by_dir.remove(&key).unwrap_or_default();
        top_files.sort_by_key(|a| std::cmp::Reverse(a.size));
        top_files.truncate(30);

        index_nodes.insert(
            key,
            FolderEntry {
                path: fnode.path.clone(),
                drive: fnode.drive.clone(),
                bytes: fnode.bytes,
                files: fnode.files,
                subdirs,
                top_files,
            },
        );
    }

    let folder_index = FolderIndex {
        roots: scan.drives.iter().map(|d| d.root.clone()).collect(),
        nodes: index_nodes,
    };

    // Top 25 folders per drive (depths 1..=3 relative to root)
    let mut top_folders_by_drive: HashMap<String, Vec<FolderNode>> = HashMap::new();
    let mut drive_base_depths: HashMap<String, usize> = HashMap::new();
    for d in &scan.drives {
        let base_d = if d.drive_label.len() <= 3 {
            0
        } else {
            path_depth(&d.drive_label)
        };
        drive_base_depths.insert(d.drive_label.to_ascii_lowercase(), base_d);
        let mut cands: Vec<FolderNode> = folder_map
            .values()
            .filter(|v| {
                v.drive.eq_ignore_ascii_case(&d.drive_label)
                    && v.depth > base_d
                    && v.depth <= base_d + 3
                    && v.bytes > 0
            })
            .cloned()
            .collect();
        cands.sort_by_key(|a| std::cmp::Reverse(a.bytes));
        cands.truncate(25);
        top_folders_by_drive.insert(d.drive_label.clone(), cands);
    }

    // Key drilldowns
    let user_profile = std::env::var("USERPROFILE")
        .unwrap_or_else(|_| r"C:\Users\Public".to_string())
        .replace('/', "\\")
        .trim_end_matches('\\')
        .to_string();
    let drilldown_prefixes = [
        user_profile.clone(),
        format!(r"{}\Games", user_profile),
        format!(r"{}\AppData", user_profile),
        format!(r"{}\AppData\Local", user_profile),
        format!(r"{}\AppData\Roaming", user_profile),
        r"D:".to_string(),
        r"D:\Games".to_string(),
        r"D:\Software".to_string(),
        r"D:\Downloads".to_string(),
        r"D:\Documents".to_string(),
        r"D:\Videos".to_string(),
    ];
    let mut drilldowns: HashMap<String, Vec<FolderNode>> = HashMap::new();
    for pref in &drilldown_prefixes {
        let pref_norm = pref.trim_end_matches('\\');
        let pref_low = format!("{}\\", pref_norm.to_ascii_lowercase());
        let target_depth = path_depth(pref_norm) + 1;
        let mut children: Vec<FolderNode> = folder_map
            .values()
            .filter(|v| {
                v.depth == target_depth
                    && v.path.to_ascii_lowercase().starts_with(&pref_low)
                    && v.bytes >= 10 * 1024 * 1024
            })
            .cloned()
            .collect();
        if !children.is_empty() {
            children.sort_by_key(|a| std::cmp::Reverse(a.bytes));
            children.truncate(20);
            drilldowns.insert(pref_norm.to_string(), children);
        }
    }

    // Single pass over files
    type SafeBucketMap = HashMap<&'static str, (u64, u64, HashMap<String, (u64, u64)>)>;
    let mut cat_map: HashMap<String, HashMap<&'static str, (u64, u64)>> = HashMap::new();
    let mut safe_buckets: SafeBucketMap = HashMap::new();
    let mut archives_user: Vec<&FileRecord> = Vec::new();
    let mut large_installers: Vec<LargeFile> = Vec::new();
    let mut dev_markers: HashMap<String, HashSet<&'static str>> = HashMap::new();
    let mut dev_folders: HashMap<(&'static str, String), (u64, u64, u64)> = HashMap::new();
    let mut vhdx_files: Vec<LargeFile> = Vec::new();
    let mut top_files_pool: HashMap<String, Vec<LargeFile>> = HashMap::new();

    let mut sys_info = SystemInfo {
        hiberfil_bytes: 0,
        pagefile_bytes: 0,
        swapfile_bytes: 0,
        winsxs_bytes: 0,
        windows_installer_bytes: 0,
        windows_old_bytes: 0,
        virtual_disks: Vec::new(),
    };

    for f in &scan.files {
        if f.is_cloud_only {
            continue;
        }
        let path_low = f.path.to_ascii_lowercase();
        let name_low = f.name.to_ascii_lowercase();

        let cat = classify_category(&path_low, &f.ext, f.scope);
        let c_ent = cat_map
            .entry(f.drive.clone())
            .or_default()
            .entry(cat)
            .or_insert((0, 0));
        c_ent.0 += f.size;
        c_ent.1 += 1;

        if f.size >= 10 * 1024 * 1024 || scan.files.len() < 10_000 {
            top_files_pool.entry(f.drive.clone()).or_default().push(LargeFile {
                path: f.path.clone(),
                name: f.name.clone(),
                ext: f.ext.clone(),
                size: f.size,
                scope: f.scope.to_string(),
                mtime: f.mtime,
            });
        }

        if path_low == r"c:\hiberfil.sys" {
            sys_info.hiberfil_bytes += f.size;
        } else if path_low == r"c:\pagefile.sys" {
            sys_info.pagefile_bytes += f.size;
        } else if path_low == r"c:\swapfile.sys" {
            sys_info.swapfile_bytes += f.size;
        } else if path_low.starts_with(r"c:\windows\winsxs\") {
            sys_info.winsxs_bytes += f.size;
        } else if path_low.starts_with(r"c:\windows\installer\") {
            sys_info.windows_installer_bytes += f.size;
        } else if path_low.starts_with(r"c:\windows.old\") {
            sys_info.windows_old_bytes += f.size;
        }

        if matches!(f.ext.as_str(), ".vhdx" | ".vhd" | ".vmdk") && f.size >= 100 * 1024 * 1024 {
            vhdx_files.push(LargeFile {
                path: f.path.clone(),
                name: f.name.clone(),
                ext: f.ext.clone(),
                size: f.size,
                scope: f.scope.to_string(),
                mtime: f.mtime,
            });
        }

        if let Some(bucket) = safe_cache_bucket(&path_low, &name_low, f.size, f.scope) {
            if f.size > 0 {
                let sb = safe_buckets.entry(bucket).or_insert_with(|| (0, 0, HashMap::new()));
                sb.0 += f.size;
                sb.1 += 1;
                let groot = cache_group_root(&f.path, bucket);
                let loc = sb.2.entry(groot).or_insert((0, 0));
                loc.0 += f.size;
                loc.1 += 1;
            }
        }

        if name_low == "cargo.toml" {
            dev_markers
                .entry(f.dir_path.to_ascii_lowercase())
                .or_default()
                .insert("cargo.toml");
        } else if name_low == "package.json" {
            dev_markers
                .entry(f.dir_path.to_ascii_lowercase())
                .or_default()
                .insert("package.json");
        }

        if f.scope != "os_system" && !path_low.contains("\\appdata\\local\\programs\\microsoft vs code\\") {
            let parts: Vec<&str> = f.path.split('\\').collect();
            if parts.len() > 2 {
                for idx in 0..(parts.len() - 1) {
                    let seg = parts[idx].to_ascii_lowercase();
                    let kind = match seg.as_str() {
                        "target" => "target",
                        "node_modules" => "node_modules",
                        ".venv" => ".venv",
                        "venv" => "venv",
                        _ => continue,
                    };
                    let root_dir = parts[..=idx].join("\\");
                    let st = dev_folders.entry((kind, root_dir)).or_insert((0, 0, 0));
                    st.0 += f.size;
                    st.1 += 1;
                    if f.mtime > st.2 {
                        st.2 = f.mtime;
                    }
                    break;
                }
            }
        }

        if f.scope == "user_data"
            && matches!(f.ext.as_str(), ".zip" | ".rar" | ".7z" | ".tar" | ".gz" | ".tgz" | ".iso")
            && f.size >= 20 * 1024 * 1024
        {
            archives_user.push(f);
        }

        if f.scope == "user_data"
            && matches!(f.ext.as_str(), ".exe" | ".msi" | ".msix" | ".iso" | ".zip" | ".rar" | ".7z")
            && f.size >= 100 * 1024 * 1024
        {
            let dir_low = f.dir_path.to_ascii_lowercase();
            if dir_low.contains("\\downloads")
                || dir_low.contains("\\desktop")
                || dir_low == r"d:\software"
                || dir_low == r"d:\games"
            {
                large_installers.push(LargeFile {
                    path: f.path.clone(),
                    name: f.name.clone(),
                    ext: f.ext.clone(),
                    size: f.size,
                    scope: f.scope.to_string(),
                    mtime: f.mtime,
                });
            }
        }
    }

    let mut top_files_by_drive: HashMap<String, Vec<LargeFile>> = HashMap::new();
    for (drv, mut list) in top_files_pool {
        list.sort_by_key(|a| std::cmp::Reverse(a.size));
        list.truncate(30);
        top_files_by_drive.insert(drv, list);
    }

    let mut categories_by_drive: HashMap<String, Vec<CategoryStat>> = HashMap::new();
    for (drv, map) in cat_map {
        let mut list: Vec<CategoryStat> = map
            .into_iter()
            .map(|(cat, (bytes, files))| CategoryStat {
                category: cat.to_string(),
                bytes,
                files,
            })
            .collect();
        list.sort_by_key(|a| std::cmp::Reverse(a.bytes));
        categories_by_drive.insert(drv, list);
    }

    let mut safe_categories: Vec<SafeCacheCategory> = Vec::new();
    let mut total_safe_bytes = 0u64;
    for (bucket, (bytes, files, roots)) in safe_buckets {
        total_safe_bytes += bytes;
        let mut locs: Vec<CacheLocation> = roots
            .into_iter()
            .map(|(p, (b, cnt))| CacheLocation {
                path: p,
                bytes: b,
                files: cnt,
            })
            .collect();
        locs.sort_by_key(|a| std::cmp::Reverse(a.bytes));
        locs.truncate(15);
        safe_categories.push(SafeCacheCategory {
            category: bucket.to_string(),
            bytes,
            files,
            top_locations: locs,
        });
    }
    safe_categories.sort_by_key(|a| std::cmp::Reverse(a.bytes));

    let user_dl_prefix = format!(r"{}\downloads\", user_profile.to_ascii_lowercase());
    let extract_prefixes = [
        r"d:\software\",
        r"d:\downloads\",
        r"d:\games\",
        user_dl_prefix.as_str(),
    ];
    let mut folders_by_parent: HashMap<String, Vec<&FolderNode>> = HashMap::new();
    let mut extract_pool_global: Vec<&FolderNode> = Vec::new();
    for fnode in folder_map.values() {
        if fnode.bytes >= 10 * 1024 * 1024 && fnode.depth >= 1 {
            if let Some(par) = parent_dir(&fnode.path) {
                folders_by_parent
                    .entry(par.to_ascii_lowercase())
                    .or_default()
                    .push(fnode);
            }
            let low = fnode.path.to_ascii_lowercase();
            if fnode.bytes >= 20 * 1024 * 1024 && extract_prefixes.iter().any(|p| low.starts_with(p)) {
                extract_pool_global.push(fnode);
            }
        }
    }

    archives_user.sort_by_key(|a| std::cmp::Reverse(a.size));
    let mut archive_extracted_pairs: Vec<ArchiveExtractedPair> = Vec::new();
    let mut seen_archives: HashSet<String> = HashSet::new();
    for arc in archives_user {
        if !seen_archives.insert(arc.path.clone()) {
            continue;
        }
        let (norm_arc, _) = normalize_product_name(&arc.name);
        let arc_stem = Path::new(&arc.name)
            .file_stem()
            .map(|s| s.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default();
        let arc_tokens = tokenize_name(&norm_arc);
        if norm_arc.len() < 4 || arc_tokens.is_empty() {
            continue;
        }
        let parent_low = arc.dir_path.to_ascii_lowercase();
        let mut pool: Vec<&FolderNode> = folders_by_parent
            .get(&parent_low)
            .cloned()
            .unwrap_or_default();
        if parent_low.contains("\\downloads") || parent_low.contains("\\software") {
            pool.extend(extract_pool_global.iter().copied());
        }

        let mut best: Option<(&FolderNode, f64)> = None;
        for cand in pool {
            if cand.path.to_ascii_lowercase() == parent_low {
                continue;
            }
            let cname = cand
                .path
                .trim_end_matches('\\')
                .rsplit('\\')
                .next()
                .unwrap_or(&cand.path);
            let (cnorm, _) = normalize_product_name(cname);
            if cnorm.len() < 4 {
                continue;
            }
            let ctokens = tokenize_name(&cnorm);
            if ctokens.is_empty() {
                continue;
            }
            let same_parent = parent_dir(&cand.path)
                .map(|p| p.to_ascii_lowercase() == parent_low)
                .unwrap_or(false);
            let exact = cname.eq_ignore_ascii_case(&arc_stem) || cnorm == norm_arc;
            let inter = arc_tokens.intersection(&ctokens).count();
            let union = arc_tokens.union(&ctokens).count();
            let jaccard = if union > 0 {
                inter as f64 / union as f64
            } else {
                0.0
            };

            let score = if exact {
                2.0 + if same_parent { 0.5 } else { 0.0 }
            } else if inter >= 2 && jaccard >= 0.6 {
                jaccard + if same_parent { 0.5 } else { 0.0 }
            } else if arc_tokens.len() == 1 && ctokens.len() == 1 && norm_arc == cnorm {
                1.5 + if same_parent { 0.5 } else { 0.0 }
            } else {
                continue;
            };

            if best.map(|(_, bs)| score > bs).unwrap_or(true) {
                best = Some((cand, score));
            }
        }

        if let Some((m, _)) = best {
            let same_parent = parent_dir(&m.path)
                .map(|p| p.to_ascii_lowercase() == parent_low)
                .unwrap_or(false);
            archive_extracted_pairs.push(ArchiveExtractedPair {
                archive_path: arc.path.clone(),
                archive_size: arc.size,
                folder_path: m.path.clone(),
                folder_size: m.bytes,
                reclaimable_bytes: arc.size,
                same_parent,
            });
        }
    }
    let archive_extracted_reclaimable_bytes: u64 =
        archive_extracted_pairs.iter().map(|p| p.archive_size).sum();
    archive_extracted_pairs.truncate(50);

    let mut version_roots: HashSet<String> = [
        r"d:\software".to_string(),
        r"d:\downloads".to_string(),
        r"d:\games".to_string(),
        format!(r"{}\downloads", user_profile.to_ascii_lowercase()),
        format!(r"{}\desktop", user_profile.to_ascii_lowercase()),
    ]
    .into_iter()
    .collect();

    for fnode in folder_map.values() {
        let base_d = drive_base_depths
            .get(&fnode.drive.to_ascii_lowercase())
            .copied()
            .unwrap_or(0);
        let bname = fnode
            .path
            .trim_end_matches('\\')
            .rsplit('\\')
            .next()
            .unwrap_or("")
            .to_ascii_lowercase();
        if fnode.depth <= base_d + 3 && matches!(bname.as_str(), "software" | "downloads" | "games") {
            version_roots.insert(fnode.path.to_ascii_lowercase());
        }
    }

    let mut version_buckets: HashMap<String, Vec<MultiVersionItem>> = HashMap::new();
    for vr in &version_roots {
        if let Some(children) = folders_by_parent.get(vr) {
            for finfo in children {
                let fname = finfo
                    .path
                    .trim_end_matches('\\')
                    .rsplit('\\')
                    .next()
                    .unwrap_or(&finfo.path)
                    .to_string();
                let (key, vsig) = normalize_product_name(&fname);
                if key.len() >= 4 && !vsig.is_empty() {
                    version_buckets.entry(key).or_default().push(MultiVersionItem {
                        name: fname,
                        path: finfo.path.clone(),
                        kind: "folder".to_string(),
                        size: finfo.bytes,
                        version: vsig,
                    });
                }
            }
        }
    }
    for f in &scan.files {
        if f.is_cloud_only || f.size < 5 * 1024 * 1024 {
            continue;
        }
        if !matches!(f.ext.as_str(), ".exe" | ".msi" | ".msix" | ".iso" | ".zip" | ".rar" | ".7z") {
            continue;
        }
        if !version_roots.contains(&f.dir_path.to_ascii_lowercase()) {
            continue;
        }
        let (key, vsig) = normalize_product_name(&f.name);
        if key.len() >= 4 && !vsig.is_empty() {
            version_buckets.entry(key).or_default().push(MultiVersionItem {
                name: f.name.clone(),
                path: f.path.clone(),
                kind: "file".to_string(),
                size: f.size,
                version: vsig,
            });
        }
    }

    let mut multi_version_groups: Vec<MultiVersionGroup> = Vec::new();
    for (key, mut items) in version_buckets {
        let distinct_vers: HashSet<&str> = items.iter().map(|i| i.version.as_str()).collect();
        if items.len() >= 2 && distinct_vers.len() >= 2 {
            items.sort_by(|a, b| {
                version_tuple(&b.version)
                    .cmp(&version_tuple(&a.version))
                    .then_with(|| b.size.cmp(&a.size))
            });
            let total_bytes: u64 = items.iter().map(|i| i.size).sum();
            let reclaimable_bytes = total_bytes.saturating_sub(items[0].size);
            multi_version_groups.push(MultiVersionGroup {
                product_key: key,
                count: items.len(),
                total_bytes,
                reclaimable_bytes,
                items,
            });
        }
    }
    multi_version_groups.sort_by_key(|a| std::cmp::Reverse(a.reclaimable_bytes));
    let multi_version_reclaimable_bytes: u64 =
        multi_version_groups.iter().map(|g| g.reclaimable_bytes).sum();
    multi_version_groups.truncate(40);

    let mut dev_build_folders: Vec<DevBuildFolder> = Vec::new();
    for ((kind, root_dir), (bytes, files_cnt, max_mt)) in dev_folders {
        if bytes < 50 * 1024 * 1024 {
            continue;
        }
        let parent_low = parent_dir(&root_dir)
            .map(|p| p.to_ascii_lowercase())
            .unwrap_or_default();
        let markers = dev_markers.get(&parent_low);
        if kind == "target" && !markers.map(|m| m.contains("cargo.toml")).unwrap_or(false) {
            continue;
        }
        if kind == "node_modules" && !markers.map(|m| m.contains("package.json")).unwrap_or(false) {
            continue;
        }
        dev_build_folders.push(DevBuildFolder {
            kind: kind.to_string(),
            path: root_dir,
            bytes,
            files: files_cnt,
            max_mtime: max_mt,
        });
    }
    dev_build_folders.sort_by_key(|a| std::cmp::Reverse(a.bytes));
    let dev_build_bytes: u64 = dev_build_folders.iter().map(|d| d.bytes).sum();
    dev_build_folders.truncate(50);

    large_installers.sort_by_key(|a| std::cmp::Reverse(a.size));
    let large_installers_bytes: u64 = large_installers.iter().map(|i| i.size).sum();
    large_installers.truncate(60);

    vhdx_files.sort_by_key(|a| std::cmp::Reverse(a.size));
    vhdx_files.truncate(20);
    sys_info.virtual_disks = vhdx_files;

    let mut skip_counts: HashMap<String, usize> = HashMap::new();
    let mut skipped_samples: Vec<SkippedEntry> = Vec::new();
    for (p, r) in &scan.skipped {
        *skip_counts.entry(r.clone()).or_insert(0) += 1;
        if r != "junction_or_symlink" && skipped_samples.len() < 40 {
            skipped_samples.push(SkippedEntry {
                path: p.clone(),
                reason: r.clone(),
            });
        }
    }
    let mut skipped_summary: Vec<SkippedSummary> = skip_counts
        .into_iter()
        .map(|(reason, count)| SkippedSummary { reason, count })
        .collect();
    skipped_summary.sort_by_key(|a| std::cmp::Reverse(a.count));

    let summary = SnapshotHeadline {
        safe_reclaimable_bytes: total_safe_bytes,
        cross_drive_user_dup_bytes: duplicates.summary.cross_drive_reclaimable_bytes,
        same_drive_user_dup_bytes: duplicates.summary.same_drive_reclaimable_bytes,
        app_pkg_dup_bytes: duplicates.summary.app_pkg_reclaimable_bytes,
        archive_extracted_bytes: archive_extracted_reclaimable_bytes,
        multi_version_bytes: multi_version_reclaimable_bytes,
        dev_build_bytes,
        large_installers_bytes,
    };

    let snapshot = ScanSnapshot {
        generated_at: iso_now_utc(),
        roots: scan.drives.iter().map(|d| d.root.clone()).collect(),
        min_dup_bytes,
        summary,
        drives: scan.drives.clone(),
        categories_by_drive,
        top_folders_by_drive,
        drilldowns,
        top_files_by_drive,
        duplicates,
        safe_reclaimable: SafeReclaimable {
            total_bytes: total_safe_bytes,
            categories: safe_categories,
        },
        review_candidates: ReviewCandidates {
            archive_extracted_pairs,
            archive_extracted_reclaimable_bytes,
            multi_version_groups,
            multi_version_reclaimable_bytes,
            large_installers,
            large_installers_bytes,
            dev_build_folders,
            dev_build_bytes,
        },
        system_info: sys_info,
        skipped_summary,
        skipped_samples,
    };

    (snapshot, folder_index)
}

pub fn seed_default_proposals(snapshot: &ScanSnapshot) -> Vec<CleanupProposal> {
    let mut out = Vec::new();
    let now = iso_now_utc();

    for cat in &snapshot.safe_reclaimable.categories {
        if cat.bytes < 500 * 1024 * 1024 {
            continue;
        }
        let paths: Vec<String> = cat
            .top_locations
            .iter()
            .filter(|l| l.bytes >= 100 * 1024 * 1024)
            .take(5)
            .map(|l| l.path.clone())
            .collect();
        if paths.is_empty() {
            continue;
        }
        let rationale = if cat.category.contains("Google DriveFS") {
            "Google Drive for Desktop local content_cache. Quit Google Drive for Desktop before clearing (or switch to Stream files in Preferences).".to_string()
        } else {
            format!("Auto-regenerated {} ({} files). Safe to clear when associated apps are closed.", cat.category, cat.files)
        };
        let cmd = default_command_preview(&paths);
        out.push(CleanupProposal {
            id: next_proposal_id("heur"),
            title: format!("Clear {} ({})", cat.category, fmt_bytes(cat.bytes)),
            tier: "safe".to_string(),
            paths,
            keep_path: None,
            estimated_bytes: cat.bytes,
            rationale,
            command_preview: cmd,
            status: "pending".to_string(),
            source: "heuristic".to_string(),
            created_at: now.clone(),
        });
    }

    for pair in snapshot.duplicates.overlapping_folders.iter().take(3) {
        if pair.shared_bytes < 1024 * 1024 * 1024 {
            continue;
        }
        let paths = vec![pair.dir_b.clone()];
        let cmd = default_command_preview(&paths);
        out.push(CleanupProposal {
            id: next_proposal_id("heur"),
            title: format!(
                "Deduplicate overlapping folders ({} shared across {} files)",
                fmt_bytes(pair.shared_bytes),
                pair.shared_files
            ),
            tier: "review".to_string(),
            paths,
            keep_path: Some(pair.dir_a.clone()),
            estimated_bytes: pair.shared_bytes,
            rationale: format!(
                "Contains {} exact duplicate files matching {}. Verify whether both working copies are needed.",
                pair.shared_files, pair.dir_a
            ),
            command_preview: cmd,
            status: "pending".to_string(),
            source: "heuristic".to_string(),
            created_at: now.clone(),
        });
    }

    let heavy_targets: Vec<&DevBuildFolder> = snapshot
        .review_candidates
        .dev_build_folders
        .iter()
        .filter(|d| d.kind == "target" && d.bytes >= 1024 * 1024 * 1024)
        .collect();
    if !heavy_targets.is_empty() {
        let total: u64 = heavy_targets.iter().map(|d| d.bytes).sum();
        let paths: Vec<String> = heavy_targets.iter().map(|d| d.path.clone()).collect();
        let cmd = default_command_preview(&paths);
        out.push(CleanupProposal {
            id: next_proposal_id("heur"),
            title: format!("Clean {} heavy Rust target/ build folders ({})", heavy_targets.len(), fmt_bytes(total)),
            tier: "review".to_string(),
            paths,
            keep_path: None,
            estimated_bytes: total,
            rationale: "Rebuildable Cargo build artifacts. Run `cargo clean` or recycle inactive target/ folders to reclaim space.".to_string(),
            command_preview: cmd,
            status: "pending".to_string(),
            source: "heuristic".to_string(),
            created_at: now.clone(),
        });
    }

    for grp in snapshot.review_candidates.multi_version_groups.iter().take(3) {
        if grp.reclaimable_bytes < 100 * 1024 * 1024 || grp.items.len() < 2 {
            continue;
        }
        let keep = grp.items[0].path.clone();
        let remove: Vec<String> = grp.items[1..].iter().map(|i| i.path.clone()).collect();
        let cmd = default_command_preview(&remove);
        out.push(CleanupProposal {
            id: next_proposal_id("heur"),
            title: format!(
                "Remove older version(s) of {} ({})",
                grp.product_key,
                fmt_bytes(grp.reclaimable_bytes)
            ),
            tier: "review".to_string(),
            paths: remove,
            keep_path: Some(keep.clone()),
            estimated_bytes: grp.reclaimable_bytes,
            rationale: format!(
                "Newer version {} ({}) is already present alongside older copies.",
                grp.items[0].version, keep
            ),
            command_preview: cmd,
            status: "pending".to_string(),
            source: "heuristic".to_string(),
            created_at: now.clone(),
        });
    }

    let big_arcs: Vec<&ArchiveExtractedPair> = snapshot
        .review_candidates
        .archive_extracted_pairs
        .iter()
        .filter(|a| a.archive_size >= 100 * 1024 * 1024)
        .collect();
    if !big_arcs.is_empty() {
        let total: u64 = big_arcs.iter().map(|a| a.archive_size).sum();
        let paths: Vec<String> = big_arcs.iter().map(|a| a.archive_path.clone()).collect();
        let cmd = default_command_preview(&paths);
        out.push(CleanupProposal {
            id: next_proposal_id("heur"),
            title: format!("Remove {} already-extracted archive(s) ({})", big_arcs.len(), fmt_bytes(total)),
            tier: "review".to_string(),
            paths,
            keep_path: Some(big_arcs[0].folder_path.clone()),
            estimated_bytes: total,
            rationale: "Original archive file(s) still sit alongside their extracted folder(s).".to_string(),
            command_preview: cmd,
            status: "pending".to_string(),
            source: "heuristic".to_string(),
            created_at: now,
        });
    }

    out
}

pub fn render_markdown_report(s: &ScanSnapshot) -> String {
    let mut out = String::new();
    out.push_str("# Drive Analyzer (Rust) — Space & Redundancy Report\n\n");
    out.push_str(&format!("Generated: `{}` (read-only)\n\n", s.generated_at));
    out.push_str("## Drives\n\n| Drive | Total | OS Used | Free | Scanned Files | Scanned Size | Time |\n| --- | ---: | ---: | ---: | ---: | ---: | ---: |\n");
    for d in &s.drives {
        out.push_str(&format!(
            "| `{}` | {} | {} | {} | {} | {} | {:.2}s |\n",
            d.root,
            fmt_bytes(d.total_bytes),
            fmt_bytes(d.used_bytes),
            fmt_bytes(d.free_bytes),
            d.scanned_files,
            fmt_bytes(d.scanned_bytes),
            d.scan_seconds
        ));
    }
    out.push_str("\n## Reclaimable Headline\n\n");
    out.push_str(&format!("- **Safe / Low-Risk Caches & Temp:** {}\n", fmt_bytes(s.summary.safe_reclaimable_bytes)));
    out.push_str(&format!("- **Cross-Drive User Duplicates:** {}\n", fmt_bytes(s.summary.cross_drive_user_dup_bytes)));
    out.push_str(&format!("- **Same-Drive User Duplicates:** {}\n", fmt_bytes(s.summary.same_drive_user_dup_bytes)));
    out.push_str(&format!("- **Heavy Dev Build Folders:** {}\n", fmt_bytes(s.summary.dev_build_bytes)));
    out.push_str(&format!("- **Multi-Version Software:** {}\n", fmt_bytes(s.summary.multi_version_bytes)));
    out.push_str(&format!("- **Archive + Extracted Pairs:** {}\n", fmt_bytes(s.summary.archive_extracted_bytes)));
    out
}

pub fn save_snapshot_and_index(
    data_dir: &Path,
    snapshot: &ScanSnapshot,
    index: &FolderIndex,
) -> Result<()> {
    fs::create_dir_all(data_dir)?;
    fs::write(
        data_dir.join("snapshot.json"),
        serde_json::to_string_pretty(snapshot)?,
    )?;
    fs::write(
        data_dir.join("folder_index.json"),
        serde_json::to_string(index)?,
    )?;
    fs::write(
        data_dir.join("report.md"),
        render_markdown_report(snapshot),
    )?;
    Ok(())
}

pub fn load_snapshot(data_dir: &Path) -> Option<ScanSnapshot> {
    let text = fs::read_to_string(data_dir.join("snapshot.json")).ok()?;
    serde_json::from_str(&text).ok()
}

pub fn load_folder_index(data_dir: &Path) -> Option<FolderIndex> {
    let text = fs::read_to_string(data_dir.join("folder_index.json")).ok()?;
    serde_json::from_str(&text).ok()
}
