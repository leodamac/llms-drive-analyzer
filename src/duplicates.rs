//! 3-stage SIMD-accelerated BLAKE3 exact duplicate engine.

use crate::model::{
    DuplicateCopy, DuplicateGroup, DuplicateReport, DuplicateSummary, FileRecord,
    OverlappingFolderPair, ScanProgress,
};
use crate::platform::to_win_long_path;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

const PARTIAL_CHUNK: usize = 65_536; // 64 KB
const FULL_BUF: usize = 1_048_576; // 1 MB

fn partial_blake3(path: &str, size: u64) -> Option<[u8; 32]> {
    let long = to_win_long_path(Path::new(path));
    let mut f = File::open(long).ok()?;
    let mut hasher = blake3::Hasher::new();
    let mut buf = vec![0u8; PARTIAL_CHUNK];

    if size <= (PARTIAL_CHUNK as u64) * 3 {
        loop {
            let n = f.read(&mut buf).ok()?;
            if n == 0 {
                break;
            }
            hasher.update(&buf[..n]);
        }
    } else {
        let n = f.read(&mut buf).ok()?;
        hasher.update(&buf[..n]);

        let mid = (size / 2).saturating_sub((PARTIAL_CHUNK / 2) as u64);
        f.seek(SeekFrom::Start(mid)).ok()?;
        let n = f.read(&mut buf).ok()?;
        hasher.update(&buf[..n]);

        let tail = size.saturating_sub(PARTIAL_CHUNK as u64);
        f.seek(SeekFrom::Start(tail)).ok()?;
        let n = f.read(&mut buf).ok()?;
        hasher.update(&buf[..n]);
    }
    Some(*hasher.finalize().as_bytes())
}

fn full_blake3(path: &str) -> Option<[u8; 32]> {
    let long = to_win_long_path(Path::new(path));
    let mut f = File::open(long).ok()?;
    let mut hasher = blake3::Hasher::new();
    let mut buf = vec![0u8; FULL_BUF];
    loop {
        let n = f.read(&mut buf).ok()?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Some(*hasher.finalize().as_bytes())
}

fn keep_priority(path: &str, mtime: u64) -> (i32, usize, std::cmp::Reverse<u64>, String) {
    let low = path.replace('/', "\\").to_ascii_lowercase();
    let name = low.rsplit('\\').next().unwrap_or(&low);
    let mut score = 50;

    for pref in [
        "\\documents\\",
        "\\pictures\\",
        "\\videos\\",
        "\\music\\",
        "\\games\\",
        "\\software\\",
        "\\projects\\",
    ] {
        if low.contains(pref) {
            score -= 20;
            break;
        }
    }
    if low.starts_with("d:\\") && !low.starts_with("d:\\downloads\\") {
        score -= 5;
    }
    if low.contains("\\downloads\\") || low.contains("\\desktop\\") {
        score += 20;
    }
    if low.contains("\\temp\\") || low.contains("\\tmp\\") || low.contains("\\cache\\") {
        score += 35;
    }
    for tok in [" - copy", "copia", "(1)", "(2)", "(3)", ".bak", "backup"] {
        if name.contains(tok) {
            score += 25;
            break;
        }
    }
    for tok in ["\\backup", "\\backups", "\\old", "\\copy"] {
        if low.contains(tok) {
            score += 15;
            break;
        }
    }

    let depth = low.bytes().filter(|&b| b == b'\\').count();
    (score, depth, std::cmp::Reverse(mtime), low)
}

fn subtree_key(dir_path: &str, max_depth: usize) -> Option<String> {
    let norm = dir_path.replace('/', "\\");
    let norm = norm.trim_end_matches('\\');
    let (drive, tail) = if norm.len() >= 2 && norm.as_bytes()[1] == b':' {
        (&norm[..2], &norm[2..])
    } else {
        ("", norm)
    };
    let parts: Vec<&str> = tail.split('\\').filter(|s| !s.is_empty()).collect();
    if parts.is_empty() {
        return None;
    }
    if parts[0].eq_ignore_ascii_case("users") {
        if parts.len() < 3 {
            return None;
        }
        let d = parts.len().min(4);
        return Some(format!("{}\\{}", drive, parts[..d].join("\\")));
    }
    if parts.len() < 2 {
        return None;
    }
    let d = parts.len().min(max_depth);
    if drive.is_empty() {
        Some(parts[..d].join("\\"))
    } else {
        Some(format!("{}\\{}", drive, parts[..d].join("\\")))
    }
}

#[allow(dead_code)]
pub fn compute_duplicate_report(
    files: &[FileRecord],
    min_dup_bytes: u64,
    hash_workers: usize,
) -> DuplicateReport {
    compute_duplicate_report_with_progress(files, min_dup_bytes, hash_workers, None)
}

pub fn compute_duplicate_report_with_progress(
    files: &[FileRecord],
    min_dup_bytes: u64,
    hash_workers: usize,
    progress: Option<&ScanProgress>,
) -> DuplicateReport {
    let t0 = Instant::now();
    let workers = hash_workers.max(1);

    // Stage 1: Group non-cloud, non-os_system files >= min_dup_bytes by exact size
    let mut by_size: HashMap<u64, Vec<usize>> = HashMap::new();
    for (idx, f) in files.iter().enumerate() {
        if f.is_cloud_only || f.scope == "os_system" || f.size < min_dup_bytes {
            continue;
        }
        by_size.entry(f.size).or_default().push(idx);
    }

    let mut size_candidates: Vec<usize> = Vec::new();
    let mut candidate_groups = 0usize;
    for indices in by_size.values() {
        if indices.len() > 1 {
            candidate_groups += 1;
            size_candidates.extend(indices.iter().copied());
        }
    }

    let candidate_files = size_candidates.len();
    if candidate_files == 0 {
        return DuplicateReport {
            summary: DuplicateSummary {
                candidate_files: 0,
                candidate_groups: 0,
                partial_survivors: 0,
                exact_dup_groups: 0,
                user_dup_groups: 0,
                user_reclaimable_bytes: 0,
                cross_drive_reclaimable_bytes: 0,
                same_drive_reclaimable_bytes: 0,
                app_pkg_dup_groups: 0,
                app_pkg_reclaimable_bytes: 0,
                total_reclaimable_bytes: 0,
                hash_seconds: 0.0,
            },
            cross_drive_user: Vec::new(),
            same_drive_user: Vec::new(),
            app_pkg_groups: Vec::new(),
            overlapping_folders: Vec::new(),
        };
    }

    // Stage 2: Parallel partial BLAKE3 hashing
    if let Some(p) = progress {
        p.start_partial_hash(candidate_files as u64);
    }
    let next_idx = AtomicUsize::new(0);
    let partial_out: parking_lot::Mutex<Vec<(usize, [u8; 32])>> =
        parking_lot::Mutex::new(Vec::with_capacity(candidate_files));

    std::thread::scope(|s| {
        for _ in 0..workers {
            s.spawn(|| {
                let mut local = Vec::new();
                let mut done_batch: u64 = 0;
                loop {
                    let i = next_idx.fetch_add(1, Ordering::Relaxed);
                    if i >= size_candidates.len() {
                        break;
                    }
                    let fidx = size_candidates[i];
                    let f = &files[fidx];
                    if let Some(h) = partial_blake3(&f.path, f.size) {
                        local.push((fidx, h));
                    }
                    done_batch += 1;
                    if done_batch >= 16 {
                        if let Some(p) = progress {
                            p.inc_partial_hash(done_batch);
                        }
                        done_batch = 0;
                    }
                }
                if done_batch > 0 {
                    if let Some(p) = progress {
                        p.inc_partial_hash(done_batch);
                    }
                }
                partial_out.lock().append(&mut local);
            });
        }
    });

    let mut by_partial: HashMap<(u64, [u8; 32]), Vec<usize>> = HashMap::new();
    for (fidx, ph) in partial_out.into_inner() {
        by_partial.entry((files[fidx].size, ph)).or_default().push(fidx);
    }

    let mut survivors: Vec<usize> = Vec::new();
    for indices in by_partial.values() {
        if indices.len() > 1 {
            survivors.extend(indices.iter().copied());
        }
    }
    let partial_survivors = survivors.len();

    // Stage 3: Parallel full BLAKE3 hashing ONLY for Stage 2 survivors
    let full_total_bytes: u64 = survivors.iter().map(|&i| files[i].size).sum();
    if let Some(p) = progress {
        p.start_full_hash(partial_survivors as u64, full_total_bytes);
    }
    let next_full = AtomicUsize::new(0);
    let full_out: parking_lot::Mutex<Vec<(usize, [u8; 32])>> =
        parking_lot::Mutex::new(Vec::with_capacity(partial_survivors));

    std::thread::scope(|s| {
        for _ in 0..workers {
            s.spawn(|| {
                let mut local = Vec::new();
                loop {
                    let i = next_full.fetch_add(1, Ordering::Relaxed);
                    if i >= survivors.len() {
                        break;
                    }
                    let fidx = survivors[i];
                    let fsize = files[fidx].size;
                    if let Some(h) = full_blake3(&files[fidx].path) {
                        local.push((fidx, h));
                    }
                    if let Some(p) = progress {
                        p.inc_full_hash(1, fsize);
                    }
                }
                full_out.lock().append(&mut local);
            });
        }
    });

    let mut by_full: HashMap<(u64, [u8; 32]), Vec<usize>> = HashMap::new();
    for (fidx, fh) in full_out.into_inner() {
        by_full.entry((files[fidx].size, fh)).or_default().push(fidx);
    }

    type ExactHashGroups = Vec<((u64, [u8; 32]), Vec<usize>)>;
    let mut exact_groups_vec: ExactHashGroups = by_full
        .into_iter()
        .filter(|(_, v)| v.len() > 1)
        .collect();
    exact_groups_vec.sort_by(|a, b| {
        let ra = a.0 .0 * (a.1.len() as u64 - 1);
        let rb = b.0 .0 * (b.1.len() as u64 - 1);
        rb.cmp(&ra)
    });

    let mut cross_drive_user = Vec::new();
    let mut same_drive_user = Vec::new();
    let mut app_pkg_groups = Vec::new();

    let mut cross_drive_reclaimable = 0u64;
    let mut same_drive_reclaimable = 0u64;
    let mut app_pkg_reclaimable = 0u64;
    let mut user_dup_groups = 0usize;
    let mut app_pkg_dup_groups = 0usize;

    let mut direct_pairs: HashMap<(String, String), OverlappingFolderPair> = HashMap::new();
    let mut subtree_pairs: HashMap<(String, String), OverlappingFolderPair> = HashMap::new();

    for ((size, hash_bytes), mut indices) in exact_groups_vec {
        let reclaimable = size * (indices.len() as u64 - 1);
        let has_user = indices.iter().any(|&i| files[i].scope == "user_data");

        indices.sort_by(|&a, &b| {
            keep_priority(&files[a].path, files[a].mtime)
                .cmp(&keep_priority(&files[b].path, files[b].mtime))
        });

        let drives: Vec<String> = indices
            .iter()
            .map(|&i| files[i].drive.clone())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();

        let copies: Vec<DuplicateCopy> = indices
            .iter()
            .map(|&i| DuplicateCopy {
                drive: files[i].drive.clone(),
                path: files[i].path.clone(),
                dir_path: files[i].dir_path.clone(),
                scope: files[i].scope.to_string(),
                mtime: files[i].mtime,
            })
            .collect();

        let hash_hex = blake3::Hash::from(hash_bytes).to_hex()[..32].to_string();
        let sample_name = files[indices[0]].name.clone();
        let entry = DuplicateGroup {
            hash: hash_hex,
            name: sample_name.clone(),
            size,
            count: indices.len(),
            reclaimable_bytes: reclaimable,
            drives: drives.clone(),
            suggested_keep: copies[0].path.clone(),
            copies,
        };

        if has_user {
            user_dup_groups += 1;
            if drives.len() > 1 {
                cross_drive_reclaimable += reclaimable;
                if cross_drive_user.len() < 150 {
                    cross_drive_user.push(entry);
                }
            } else {
                same_drive_reclaimable += reclaimable;
                if same_drive_user.len() < 150 {
                    same_drive_user.push(entry);
                }
            }

            let dirs: Vec<String> = indices
                .iter()
                .map(|&i| files[i].dir_path.clone())
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect();
            for i in 0..dirs.len() {
                for j in (i + 1)..dirs.len() {
                    let (da, db) = (&dirs[i], &dirs[j]);
                    let la = format!("{}\\", da.to_ascii_lowercase().trim_end_matches('\\'));
                    let lb = format!("{}\\", db.to_ascii_lowercase().trim_end_matches('\\'));
                    if la.starts_with(&lb) || lb.starts_with(&la) {
                        continue;
                    }
                    let st = direct_pairs
                        .entry((da.clone(), db.clone()))
                        .or_insert_with(|| OverlappingFolderPair {
                            dir_a: da.clone(),
                            dir_b: db.clone(),
                            shared_files: 0,
                            shared_bytes: 0,
                            samples: Vec::new(),
                            kind: "exact_dir".to_string(),
                        });
                    st.shared_files += 1;
                    st.shared_bytes += size;
                    if st.samples.len() < 5 {
                        st.samples.push(sample_name.clone());
                    }
                }
            }

            let subtrees: Vec<String> = indices
                .iter()
                .filter_map(|&i| subtree_key(&files[i].dir_path, 3))
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect();
            for i in 0..subtrees.len() {
                for j in (i + 1)..subtrees.len() {
                    let (sa, sb) = (&subtrees[i], &subtrees[j]);
                    let la = format!("{}\\", sa.to_ascii_lowercase().trim_end_matches('\\'));
                    let lb = format!("{}\\", sb.to_ascii_lowercase().trim_end_matches('\\'));
                    if la.starts_with(&lb) || lb.starts_with(&la) {
                        continue;
                    }
                    let st = subtree_pairs
                        .entry((sa.clone(), sb.clone()))
                        .or_insert_with(|| OverlappingFolderPair {
                            dir_a: sa.clone(),
                            dir_b: sb.clone(),
                            shared_files: 0,
                            shared_bytes: 0,
                            samples: Vec::new(),
                            kind: "folder_tree".to_string(),
                        });
                    st.shared_files += 1;
                    st.shared_bytes += size;
                    if st.samples.len() < 5 {
                        st.samples.push(sample_name.clone());
                    }
                }
            }
        } else {
            app_pkg_dup_groups += 1;
            app_pkg_reclaimable += reclaimable;
            if app_pkg_groups.len() < 40 {
                app_pkg_groups.push(entry);
            }
        }
    }

    let mut seen_pairs: HashSet<(String, String)> = HashSet::new();
    let mut overlapping_folders: Vec<OverlappingFolderPair> = Vec::new();
    for st in subtree_pairs.values() {
        if (st.shared_files >= 3 && st.shared_bytes >= 25 * 1024 * 1024)
            || st.shared_bytes >= 200 * 1024 * 1024
        {
            seen_pairs.insert((st.dir_a.to_ascii_lowercase(), st.dir_b.to_ascii_lowercase()));
            overlapping_folders.push(st.clone());
        }
    }
    for st in direct_pairs.values() {
        if (st.shared_files >= 2 && st.shared_bytes >= 10 * 1024 * 1024)
            || st.shared_bytes >= 100 * 1024 * 1024
        {
            let key_low = (st.dir_a.to_ascii_lowercase(), st.dir_b.to_ascii_lowercase());
            if seen_pairs.contains(&key_low) {
                continue;
            }
            if let (Some(sa), Some(sb)) = (subtree_key(&st.dir_a, 3), subtree_key(&st.dir_b, 3)) {
                let pair = if sa <= sb { (sa, sb) } else { (sb, sa) };
                if let Some(parent) = subtree_pairs.get(&pair) {
                    if parent.shared_bytes >= st.shared_bytes
                        && (st.shared_bytes as f64) <= (parent.shared_bytes as f64) * 0.9
                    {
                        continue;
                    }
                }
            }
            overlapping_folders.push(st.clone());
        }
    }
    overlapping_folders.sort_by_key(|a| std::cmp::Reverse(a.shared_bytes));
    overlapping_folders.truncate(60);

    let hash_seconds = (t0.elapsed().as_secs_f64() * 100.0).round() / 100.0;
    let user_reclaimable = cross_drive_reclaimable + same_drive_reclaimable;

    DuplicateReport {
        summary: DuplicateSummary {
            candidate_files,
            candidate_groups,
            partial_survivors,
            exact_dup_groups: user_dup_groups + app_pkg_dup_groups,
            user_dup_groups,
            user_reclaimable_bytes: user_reclaimable,
            cross_drive_reclaimable_bytes: cross_drive_reclaimable,
            same_drive_reclaimable_bytes: same_drive_reclaimable,
            app_pkg_dup_groups,
            app_pkg_reclaimable_bytes: app_pkg_reclaimable,
            total_reclaimable_bytes: user_reclaimable + app_pkg_reclaimable,
            hash_seconds,
        },
        cross_drive_user,
        same_drive_user,
        app_pkg_groups,
        overlapping_folders,
    }
}
