#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
//! CLI & GUI entrypoint for drive-analyzer.

mod analyzer;
mod cleaner;
mod duplicates;
mod gui;
mod llm;
mod logger;
mod mcp;
mod model;
mod platform;
mod proposals;
mod scanner;
mod server;
mod updater;

use analyzer::{
    build_snapshot_and_index, fmt_bytes, load_snapshot, render_markdown_report,
    save_snapshot_and_index, seed_default_proposals,
};
use anyhow::Result;
use clap::{Parser, Subcommand};
use proposals::merge_heuristic_proposals;
use scanner::scan_roots;
use std::path::PathBuf;

fn default_data_dir() -> PathBuf {
    let cwd_data = PathBuf::from("data");
    if cwd_data.is_dir() {
        return cwd_data;
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(parent) = exe.parent() {
            let exe_data = parent.join("data");
            if exe_data.is_dir() {
                return exe_data;
            }
        }
    }
    if let Ok(local_app) = std::env::var("LOCALAPPDATA") {
        return PathBuf::from(local_app).join("drive-analyzer");
    }
    cwd_data
}

#[derive(Parser)]
#[command(
    name = "drive-analyzer",
    version,
    about = "Fast Rust Windows disk space & BLAKE3 duplicate analyzer with native desktop UI, optional Web UI, and MCP server"
)]
struct Cli {
    /// Data directory for snapshot.json, folder_index.json, and proposals.json
    #[arg(long, global = true)]
    data_dir: Option<PathBuf>,

    #[command(subcommand)]
    command: Option<Commands>,
}

#[derive(Subcommand)]
enum Commands {
    /// Scan drives/folders read-only, compute 3-stage BLAKE3 duplicates, and save snapshot + proposals
    Scan {
        #[arg(required = true)]
        roots: Vec<String>,
        #[arg(long, default_value_t = 1.0)]
        min_dup_mb: f64,
        #[arg(long, default_value_t = 8)]
        workers: usize,
        #[arg(long, default_value_t = 6)]
        hash_workers: usize,
    },
    /// Print summary & regenerate Markdown report from saved snapshot.json (no disk reads)
    Analyze,
    /// Launch the native Windows desktop GUI (default when no subcommand is given)
    Ui,
    /// Launch the native Windows desktop GUI
    Gui,
    /// Start the optional standalone browser HTTP Web UI server
    Web {
        #[arg(long, default_value_t = 7842)]
        port: u16,
        #[arg(long)]
        ui_html: Option<PathBuf>,
    },
    /// Run the MCP stdio server (for Antigravity, Claude Desktop, Cursor, etc.)
    Mcp {
        #[arg(long)]
        ui_html: Option<PathBuf>,
    },
    /// Check GitHub Releases for a newer version of drive-analyzer
    CheckUpdate,
}

#[cfg(windows)]
fn attach_parent_console_if_cli() {
    const ATTACH_PARENT_PROCESS: u32 = 0xFFFF_FFFF;

    #[link(name = "kernel32")]
    extern "system" {
        fn AttachConsole(dwProcessId: u32) -> i32;
    }

    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() || args.iter().any(|a| a == "mcp") {
        return;
    }
    unsafe {
        AttachConsole(ATTACH_PARENT_PROCESS);
    }
}

fn main() -> Result<()> {
    #[cfg(windows)]
    attach_parent_console_if_cli();

    let cli = Cli::parse();
    let data_dir = cli.data_dir.clone().unwrap_or_else(default_data_dir);
    logger::init(&data_dir);

    if let Err(err) = run_cli(cli, data_dir) {
        logger::error(&format!("Application error: {:#}", err));
        return Err(err);
    }
    Ok(())
}

fn run_cli(cli: Cli, data_dir: PathBuf) -> Result<()> {

    match cli.command.unwrap_or(Commands::Gui) {
        Commands::Scan {
            roots,
            min_dup_mb,
            workers,
            hash_workers,
        } => {
            println!(
                "[scan] Scanning {:?} (workers={}, hash_workers={}) ...",
                roots, workers, hash_workers
            );
            let scan_out = scan_roots(&roots, workers);
            for d in &scan_out.drives {
                println!(
                    "  -> {}: {} files, {} scanned (OS used: {}, free: {}), skipped errors: {}, time: {:.2}s",
                    d.drive_label,
                    d.scanned_files,
                    fmt_bytes(d.scanned_bytes),
                    fmt_bytes(d.used_bytes),
                    fmt_bytes(d.free_bytes),
                    d.skipped_errors,
                    d.scan_seconds
                );
            }

            let min_bytes = (min_dup_mb * 1024.0 * 1024.0) as u64;
            println!(
                "[analyze] Computing 3-stage BLAKE3 duplicates >= {} and building folder index ...",
                fmt_bytes(min_bytes)
            );
            let (snap, idx) = build_snapshot_and_index(&scan_out, min_bytes, hash_workers);
            let heur = seed_default_proposals(&snap);
            save_snapshot_and_index(&data_dir, &snap, &idx)?;
            let merged = merge_heuristic_proposals(&data_dir, heur)?;

            println!(
                "  -> BLAKE3 hash time: {:.2}s | candidates: {} -> survivors: {} -> exact dup groups: {}",
                snap.duplicates.summary.hash_seconds,
                snap.duplicates.summary.candidate_files,
                snap.duplicates.summary.partial_survivors,
                snap.duplicates.summary.exact_dup_groups
            );
            println!("  -> Safe reclaimable:      {}", fmt_bytes(snap.summary.safe_reclaimable_bytes));
            println!("  -> Cross-drive user dups: {}", fmt_bytes(snap.summary.cross_drive_user_dup_bytes));
            println!("  -> Same-drive user dups:  {}", fmt_bytes(snap.summary.same_drive_user_dup_bytes));
            println!("  -> Heavy dev builds:      {}", fmt_bytes(snap.summary.dev_build_bytes));
            println!("  -> Seeded proposals:      {} (saved in {})", merged.len(), data_dir.display());
        }
        Commands::Analyze => {
            let Some(snap) = load_snapshot(&data_dir) else {
                anyhow::bail!("No snapshot.json found in {}", data_dir.display());
            };
            let md = render_markdown_report(&snap);
            std::fs::write(data_dir.join("report.md"), &md)?;
            println!("{}", md);
        }
        Commands::Ui | Commands::Gui => {
            gui::run_native_gui(data_dir)?;
        }
        Commands::Web { port, ui_html } => {
            server::run_server(data_dir, port, ui_html)?;
        }
        Commands::Mcp { ui_html } => {
            mcp::run_mcp_stdio(data_dir, ui_html)?;
        }
        Commands::CheckUpdate => match updater::check_for_update()? {
            updater::UpdateCheckOutcome::UpdateAvailable(info) => {
                println!(
                    "Update available: v{} -> v{} ({})\nRelease URL: {}",
                    updater::CURRENT_VERSION,
                    info.version,
                    info.name,
                    info.html_url
                );
            }
            updater::UpdateCheckOutcome::UpToDate { latest_version } => {
                println!(
                    "Up to date: current v{}, latest GitHub release v{}",
                    updater::CURRENT_VERSION,
                    latest_version
                );
            }
        },
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cleaner::{permanent_delete, validate_path_safe};
    use crate::mcp::handle_json_rpc_line;
    use crate::model::ScanProgress;
    use crate::platform::{classify_scope, is_cloud_only, FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS};
    use crate::proposals::{add_proposal, generate_cleanup_script, load_proposals, update_status};
    use serde_json::Value;
    use std::fs;
    use tempfile::TempDir;

    #[test]
    fn test_scope_and_cloud_attributes() {
        assert_eq!(classify_scope(r"C:\Windows\System32\kernel32.dll"), "os_system");
        assert_eq!(classify_scope(r"D:\$RECYCLE.BIN\file.bin"), "os_system");
        assert_eq!(classify_scope(r"C:\Program Files\Git\git.exe"), "app_or_pkg");
        assert_eq!(classify_scope(r"D:\Proj\app\node_modules\x\a.js"), "app_or_pkg");
        assert_eq!(classify_scope(r"D:\Documents\file.pdf"), "user_data");

        assert!(is_cloud_only(FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS));
        assert!(!is_cloud_only(0x20));
    }

    #[test]
    fn test_scan_progress_lifecycle() {
        let p = ScanProgress::new();
        assert!(p.try_start(2, 1_000_000));
        assert!(!p.try_start(2, 1_000_000)); // cannot double-start

        p.set_drive(1, r"C:\");
        p.add_scanned(500, 500_000);
        let s1 = p.snapshot();
        assert!(s1.running);
        assert_eq!(s1.phase, "scanning");
        assert!(s1.percent > 0.0 && s1.percent <= 25.0);

        p.start_partial_hash(100);
        p.inc_partial_hash(50);
        let s2 = p.snapshot();
        assert_eq!(s2.phase, "hashing_partial");
        assert!(s2.percent >= 25.0 && s2.percent <= 40.0);

        p.start_full_hash(10, 10_000);
        p.inc_full_hash(5, 5_000);
        let s3 = p.snapshot();
        assert_eq!(s3.phase, "hashing_full");
        assert!(s3.percent >= 40.0 && s3.percent <= 95.0);

        p.set_phase("analyzing", "Analyzing...");
        assert_eq!(p.snapshot().percent, 96.0);

        p.finish_ok("Done");
        let s4 = p.snapshot();
        assert!(!s4.running);
        assert_eq!(s4.phase, "done");
        assert_eq!(s4.percent, 100.0);
    }

    #[test]
    fn test_cleaner_safety_blocklist_and_temp_delete() {
        assert!(validate_path_safe(r"C:\").is_err());
        assert!(validate_path_safe(r"D:\").is_err());
        assert!(validate_path_safe(r"C:\Windows\WinSxS").is_err());
        if let Ok(profile) = std::env::var("USERPROFILE") {
            assert!(validate_path_safe(&profile).is_err());
            assert!(validate_path_safe(&format!(r"{}\AppData\Local\Temp\junk", profile)).is_ok());
        }
        assert!(validate_path_safe(r"C:\pagefile.sys").is_err());

        let tmp = TempDir::new().unwrap();
        let junk = tmp.path().join("junk_cache.tmp");
        fs::write(&junk, b"hello").unwrap();
        assert!(junk.exists());
        permanent_delete(&junk.to_string_lossy()).unwrap();
        assert!(!junk.exists());

        let data_dir = tmp.path().join("data");
        let prop = add_proposal(
            &data_dir,
            "Clean temp".to_string(),
            "safe".to_string(),
            vec![junk.to_string_lossy().into_owned()],
            None,
            5,
            "test".to_string(),
            None,
            "test".to_string(),
        )
        .unwrap();
        let upd = update_status(&data_dir, &prop.id, "executed").unwrap().unwrap();
        assert_eq!(upd.status, "executed");
    }

    #[test]
    fn test_3stage_blake3_duplicates_and_heuristics() {
        let tmp = TempDir::new().unwrap();
        let root_c = tmp.path().join("RootC");
        let root_d = tmp.path().join("RootD");
        let c_dl = root_c.join("Downloads").join("Pack");
        let d_docs = root_d.join("Documents").join("Pack");
        fs::create_dir_all(&c_dl).unwrap();
        fs::create_dir_all(&d_docs).unwrap();

        let mut p1 = vec![0x41u8; 300_000];
        p1[150_000] = 0x55;
        let mut p1_diff_mid = p1.clone();
        p1_diff_mid[150_000] = 0xAA;

        fs::write(c_dl.join("a.bin"), &p1).unwrap();
        fs::write(d_docs.join("a.bin"), &p1).unwrap();
        fs::write(c_dl.join("not_dup.bin"), &p1_diff_mid).unwrap();

        let gdrive = root_c
            .join("Users")
            .join("Moncho")
            .join("AppData")
            .join("Local")
            .join("Google")
            .join("DriveFS")
            .join("123")
            .join("content_cache");
        fs::create_dir_all(&gdrive).unwrap();
        fs::write(gdrive.join("cache_blob"), vec![0x11u8; 1024 * 1024]).unwrap();

        let soft = root_d.join("Software");
        fs::create_dir_all(&soft).unwrap();
        fs::write(soft.join("Clip.Studio.Paint.EX.v3.0.0.x64.exe"), vec![0x22u8; 6 * 1024 * 1024]).unwrap();
        fs::write(soft.join("Clip Studio Paint EX 5.1.2 (x64) Multilingual.exe"), vec![0x33u8; 7 * 1024 * 1024]).unwrap();

        let proj = root_d.join("MyRustProj");
        fs::create_dir_all(proj.join("target").join("debug")).unwrap();
        fs::write(proj.join("Cargo.toml"), "[package]\nname='x'\n").unwrap();
        fs::write(proj.join("target").join("debug").join("big.rlib"), vec![0x44u8; 52 * 1024 * 1024]).unwrap();

        let scan_out = scan_roots(
            &[
                root_c.to_string_lossy().into_owned(),
                root_d.to_string_lossy().into_owned(),
            ],
            4,
        );
        let (snap, idx) = build_snapshot_and_index(&scan_out, 100_000, 4);

        assert_eq!(snap.duplicates.summary.exact_dup_groups, 1);
        assert_eq!(snap.duplicates.summary.cross_drive_reclaimable_bytes, 300_000);
        assert!(snap.duplicates.cross_drive_user[0].suggested_keep.contains("Documents"));
        assert!(snap
            .safe_reclaimable
            .categories
            .iter()
            .any(|c| c.category.contains("Google DriveFS") && c.bytes == 1024 * 1024));
        assert!(!snap.review_candidates.multi_version_groups.is_empty());
        assert_eq!(snap.review_candidates.multi_version_groups[0].items[0].version, "5.1.2");
        assert!(snap
            .review_candidates
            .dev_build_folders
            .iter()
            .any(|d| d.kind == "target"));
        assert!(!idx.roots.is_empty());

        let data_dir = tmp.path().join("data");
        save_snapshot_and_index(&data_dir, &snap, &idx).unwrap();
        let prop = add_proposal(
            &data_dir,
            "Test Cleanup".to_string(),
            "safe".to_string(),
            vec![gdrive.join("cache_blob").to_string_lossy().into_owned()],
            None,
            1024 * 1024,
            "Test rationale".to_string(),
            None,
            "test".to_string(),
        )
        .unwrap();
        update_status(&data_dir, &prop.id, "approved").unwrap();
        let all = load_proposals(&data_dir);
        let script = generate_cleanup_script(&all, true);
        assert!(script.contains("SendToRecycleBin"));
        assert!(script.contains("Test Cleanup"));

        let init_resp: Value = serde_json::from_str(
            &handle_json_rpc_line(r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#, &data_dir, None).unwrap(),
        )
        .unwrap();
        assert_eq!(init_resp["result"]["serverInfo"]["name"], "drive-analyzer");

        let tools_resp: Value = serde_json::from_str(
            &handle_json_rpc_line(r#"{"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}}"#, &data_dir, None).unwrap(),
        )
        .unwrap();
        assert!(tools_resp["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["name"] == "open_drive_dashboard"));

        let res_resp: Value = serde_json::from_str(
            &handle_json_rpc_line(
                r#"{"jsonrpc":"2.0","id":3,"method":"resources/read","params":{"uri":"ui://drive-analyzer/app.html"}}"#,
                &data_dir,
                None,
            )
            .unwrap(),
        )
        .unwrap();
        assert_eq!(res_resp["result"]["contents"][0]["mimeType"], "text/html;profile=mcp-app");

        let dash_resp: Value = serde_json::from_str(
            &handle_json_rpc_line(
                r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"open_drive_dashboard","arguments":{}}}"#,
                &data_dir,
                None,
            )
            .unwrap(),
        )
        .unwrap();
        assert_eq!(dash_resp["result"]["structuredContent"]["empty"], false);
    }
}
