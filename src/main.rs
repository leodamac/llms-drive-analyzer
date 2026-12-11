#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
//! CLI & GUI entrypoint for llms-drive-analyzer.

mod ai;
mod gui;
mod hardware;
mod installer;
mod llm;
mod logger;
mod mcp;
mod server;
mod updater;

use anyhow::Result;
use clap::{Parser, Subcommand};
use std::path::PathBuf;

#[derive(Parser)]
#[command(
    name = "llms-drive-analyzer",
    version,
    about = "Cross-platform AI ecosystem, LLM runtime, MCP, skill, rule & plugin analyzer, doctor, and drift diff tool"
)]
struct Cli {
    #[command(subcommand)]
    command: Option<Commands>,
}

#[derive(Subcommand)]
enum Commands {
    /// Scan AI harnesses, local LLM runtimes/routers, skills, rules, plugins, hooks, MCPs, and models
    Scan {
        /// Run deep scan across all available drives/volumes for non-standard installations
        #[arg(long, default_value_t = false)]
        deep: bool,
        /// Extra project directories to include
        #[arg(long)]
        roots: Vec<PathBuf>,
    },
    /// Run Config Doctor / Spec Linter across discovered AI configs
    Doctor {
        #[arg(long, default_value_t = false)]
        deep: bool,
        #[arg(long)]
        roots: Vec<PathBuf>,
    },
    /// Show a git-style unified diff between two drifted AI files
    Diff { path_a: String, path_b: String },
    /// Enable or disable an Antigravity plugin in config.json
    TogglePlugin {
        plugin_name: String,
        #[arg(long)]
        enabled: bool,
        #[arg(long)]
        config: Option<PathBuf>,
    },
    /// Profile local CPU, RAM, GPU/VRAM, live LLM runtimes, micro-benchmark, and max parameter capacity
    Hardware,
    /// Export an agent-friendly OKF Markdown Wiki + llms.txt knowledge base
    ExportWiki {
        /// Output directory for the generated OKF wiki
        #[arg(long)]
        out: PathBuf,
        #[arg(long, default_value_t = false)]
        deep: bool,
        #[arg(long)]
        roots: Vec<PathBuf>,
    },
    /// Check GitHub Releases for a newer version of llms-drive-analyzer
    CheckUpdate,
    /// Launch the native desktop GUI (default)
    Gui,
    /// Start the embedded HTTP API & Web UI server
    Web {
        #[arg(long, default_value_t = 7842)]
        port: u16,
    },
    /// Run the MCP stdio server
    Mcp {
        /// Allow user-approved changes to audited files and local exports
        #[arg(long)]
        allow_changes: bool,
    },
    #[command(hide = true)]
    InstallerCodexConfig { input: PathBuf, output: PathBuf },
}

#[cfg(windows)]
fn attach_parent_console_if_cli() {
    const ATTACH_PARENT_PROCESS: u32 = 0xFFFF_FFFF;
    #[link(name = "kernel32")]
    extern "system" {
        fn AttachConsole(dwProcessId: u32) -> i32;
    }
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() || matches!(args[0].as_str(), "mcp" | "installer-codex-config") {
        return;
    }
    unsafe {
        AttachConsole(ATTACH_PARENT_PROCESS);
    }
}

fn main() -> Result<()> {
    #[cfg(windows)]
    attach_parent_console_if_cli();

    if let Some(local) = dirs::data_local_dir() {
        logger::init(&local.join("llms-drive-analyzer"));
    }

    let cli = Cli::parse();
    match cli.command.unwrap_or(Commands::Gui) {
        Commands::InstallerCodexConfig { input, output } => {
            installer::prepare_codex_config(&input, &output)?;
        }
        Commands::Scan { deep, roots } => {
            let bundle = ai::run_audit(deep, &roots);
            println!(
                "[scan] Mode: {} | Artifacts: {} | Est. Tokens: {} | Time: {:.2}s",
                bundle.scan.mode,
                bundle.scan.total_artifacts,
                bundle.scan.total_tokens_est,
                bundle.scan.scan_seconds
            );
            println!("  By Harness: {:?}", bundle.scan.by_harness);
            println!("  By Kind:    {:?}", bundle.scan.by_kind);
            println!(
                "  Doctor:     {} errors, {} warnings, {} infos",
                bundle.doctor.errors, bundle.doctor.warnings, bundle.doctor.infos
            );
            println!(
                "  Multi-Harness Overlaps: {} groups ({} drifted, {} mirrored, {} shadowed, {} symlinked)",
                bundle.multi_harness.total_groups,
                bundle.multi_harness.drifted_count,
                bundle.multi_harness.mirrored_count,
                bundle.multi_harness.shadow_count,
                bundle.multi_harness.symlinked_count
            );
            if bundle.scan.offer_deep_scan {
                println!(
                    "\n[tip] Normal scan finished. Re-run with `scan --deep` to search non-standard locations across all drives."
                );
            }
        }
        Commands::Doctor { deep, roots } => {
            let bundle = ai::run_audit(deep, &roots);
            println!(
                "[doctor] {} errors, {} warnings, {} infos ({} artifacts checked)",
                bundle.doctor.errors,
                bundle.doctor.warnings,
                bundle.doctor.infos,
                bundle.scan.total_artifacts
            );
            for d in &bundle.doctor.diagnostics {
                println!(
                    "  [{}] {} ({}) {}\n    -> {}\n    Fix: {}",
                    d.severity.as_str(),
                    d.rule_id,
                    d.harness,
                    d.path,
                    d.message,
                    d.suggested_fix
                );
            }
        }
        Commands::Diff { path_a, path_b } => {
            let (unified, _) = ai::compute_file_diff(&path_a, &path_b)?;
            println!("{}", unified);
        }
        Commands::TogglePlugin {
            plugin_name,
            enabled,
            config,
        } => {
            let cfg_path = ai::toggle_plugin(&plugin_name, enabled, config)?;
            println!(
                "[toggle-plugin] Set `{}` enabled={} in {}",
                plugin_name,
                enabled,
                cfg_path.display()
            );
        }
        Commands::Hardware => {
            let hw = hardware::probe_hardware_and_capacity();
            println!(
                "[hardware] {} ({}) | CPU: {} ({} threads) | RAM: {:.1}/{:.1} GB avail",
                hw.os, hw.arch, hw.cpu_brand, hw.logical_cores, hw.ram_available_gb, hw.ram_total_gb
            );
            for g in &hw.gpus {
                println!(
                    "  GPU: {} | VRAM: {:?} MB (source: {})",
                    g.name, g.vram_total_mb, g.source
                );
            }
            println!(
                "  Benchmark ({}ms): RAM {:.1} GB/s | CPU {:.1} GFLOPS | Disk Cold {:?} MB/s | Disk Cached {:?} MB/s",
                hw.benchmark.benchmark_ms,
                hw.benchmark.ram_bandwidth_gb_s,
                hw.benchmark.cpu_fp32_gflops,
                hw.benchmark.disk_cold_read_mb_s.map(|v| v.round()),
                hw.benchmark.disk_cached_read_mb_s.map(|v| v.round())
            );
            let live: Vec<String> = hw
                .live_runtimes
                .iter()
                .filter(|r| r.running)
                .map(|r| format!("{}:{}", r.name, r.port))
                .collect();
            println!("  Live Local Runtimes: {:?}", live);
            println!("  Capacity Matrix (Q4_K_M @ 8k ctx):");
            for c in hw.capacity_matrix.iter().filter(|c| c.quant == "Q4_K_M") {
                println!(
                    "    {:>5.0}B {} -> {:.1} GB | {:<14} | est CPU: {:?} tok/s",
                    c.params_b, c.quant, c.est_total_gb_8k_ctx, c.fit, c.est_cpu_tok_s
                );
            }
        }
        Commands::ExportWiki { out, deep, roots } => {
            let bundle = ai::run_audit(deep, &roots);
            let hw = hardware::probe_hardware_and_capacity();
            let dir = ai::export_okf_wiki(&out, &bundle, Some(&hw))?;
            println!(
                "[export-wiki] Generated OKF Agent Wiki + llms.txt at {}",
                dir.display()
            );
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
        Commands::Gui => gui::run_native_gui()?,
        Commands::Web { port } => server::run_server(port)?,
        Commands::Mcp { allow_changes } => mcp::run_mcp_stdio(allow_changes)?,
    }
    Ok(())
}

#[cfg(test)]
mod integration_tests {
    use super::*;
    use crate::ai::drift::OverlapKind;
    use crate::ai::validator::{
        RULE_LEGACY_CURSORRULES, RULE_MCP_VSCODE_WRONG_KEY, RULE_SKILL_MISSING_FM,
    };
    use serde_json::Value;
    use std::fs;
    use tempfile::TempDir;

    /// Single Source of Truth test fixture creating a realistic multi-harness workspace.
    struct TestWorkspace {
        dir: TempDir,
        drifted_a: PathBuf,
        drifted_b: PathBuf,
    }

    impl TestWorkspace {
        fn build() -> Self {
            let dir = TempDir::new().expect("create tempdir");
            let root = dir.path();

            // Mark as git project root
            fs::create_dir_all(root.join(".git")).unwrap();

            // 1. Drifted skill across two harnesses (.agents vs .claude)
            let skill_a_dir = root.join(".agents").join("skills").join("deploy-kit");
            let skill_b_dir = root.join(".claude").join("skills").join("deploy-kit");
            fs::create_dir_all(&skill_a_dir).unwrap();
            fs::create_dir_all(&skill_b_dir).unwrap();
            let drifted_a = skill_a_dir.join("SKILL.md");
            let drifted_b = skill_b_dir.join("SKILL.md");
            fs::write(
                &drifted_a,
                "---\nname: deploy-kit\ndescription: Deploy workflow\n---\nstep1\nold_step\n",
            )
            .unwrap();
            fs::write(
                &drifted_b,
                "---\nname: deploy-kit\ndescription: Deploy workflow\n---\nstep1\nnew_step\n",
            )
            .unwrap();

            // 2. Skill missing frontmatter -> triggers RULE_SKILL_MISSING_FM
            let bad_skill = root.join(".cursor").join("skills").join("broken-skill");
            fs::create_dir_all(&bad_skill).unwrap();
            fs::write(bad_skill.join("SKILL.md"), "# No frontmatter here").unwrap();

            // 3. VS Code MCP config with wrong root key -> triggers RULE_MCP_VSCODE_WRONG_KEY
            fs::create_dir_all(root.join(".vscode")).unwrap();
            fs::write(
                root.join(".vscode").join("mcp.json"),
                r#"{"mcpServers": {"demo": {"command": "node"}}}"#,
            )
            .unwrap();

            // 4. Legacy .cursorrules -> triggers RULE_LEGACY_CURSORRULES
            fs::write(root.join(".cursorrules"), "Use strict types.").unwrap();

            // 5. Local LLM runtime config (Ollama Modelfile + LiteLLM)
            fs::write(root.join("Modelfile"), "FROM llama3.2\n").unwrap();
            fs::write(root.join("litellm_config.yaml"), "model_list: []\n").unwrap();

            Self {
                dir,
                drifted_a,
                drifted_b,
            }
        }
    }

    #[test]
    fn end_to_end_audit_detects_harnesses_doctor_rules_and_drift_diff() {
        let ws = TestWorkspace::build();
        let bundle = ai::run_audit(true, &[ws.dir.path().to_path_buf()]);

        assert!(bundle.scan.total_artifacts >= 7);
        assert!(!bundle.scan.offer_deep_scan);

        // Doctor must fire canonical SSOT rule IDs
        let rule_ids: Vec<&str> = bundle
            .doctor
            .diagnostics
            .iter()
            .map(|d| d.rule_id.as_str())
            .collect();
        assert!(rule_ids.contains(&RULE_MCP_VSCODE_WRONG_KEY));
        assert!(rule_ids.contains(&RULE_SKILL_MISSING_FM));
        assert!(rule_ids.contains(&RULE_LEGACY_CURSORRULES));

        // Multi-harness drift must detect deploy-kit and produce a real git diff
        let drift_group = bundle
            .multi_harness
            .groups
            .iter()
            .find(|g| g.canonical_name == "deploy-kit")
            .expect("deploy-kit overlap group");
        assert_eq!(drift_group.overlap_kind, OverlapKind::DriftedMultiHarness);
        let diff = drift_group.unified_diff.as_deref().unwrap_or("");
        assert!(diff.contains("old_step") && diff.contains("new_step"));

        // Syncing resolves the drift into a clean mirror
        ai::sync_drift_file(&ws.drifted_b, &ws.drifted_a).unwrap();
        let after = ai::run_audit(true, &[ws.dir.path().to_path_buf()]);
        let after_group = after
            .multi_harness
            .groups
            .iter()
            .find(|g| g.canonical_name == "deploy-kit")
            .expect("deploy-kit after sync");
        assert_eq!(after_group.overlap_kind, OverlapKind::MirroredMultiHarness);
    }

    #[test]
    fn mcp_json_rpc_initialize_and_tools_contract() {
        let init: Value = serde_json::from_str(
            &mcp::handle_json_rpc_line(
                r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#,
            )
            .unwrap(),
        )
        .unwrap();
        assert_eq!(init["result"]["serverInfo"]["name"], "llms-drive-analyzer");

        let tools: Value = serde_json::from_str(
            &mcp::handle_json_rpc_line(
                r#"{"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}}"#,
            )
            .unwrap(),
        )
        .unwrap();
        let names: Vec<&str> = tools["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|t| t["name"].as_str())
            .collect();
        assert!(names.contains(&"scan_ai_ecosystem"));
        assert!(names.contains(&"run_ai_doctor"));
        assert!(names.contains(&"get_ai_drift_diff"));
        assert!(names.contains(&"toggle_ai_plugin"));
        assert!(names.contains(&"get_hardware_and_capacity"));
    }

    #[test]
    fn hardware_profiler_measures_real_invariants() {
        let hw = hardware::probe_hardware_and_capacity();
        assert!(hw.logical_cores >= 1);
        assert!(hw.ram_total_gb > 0.0);
        assert!(hw.benchmark.ram_bandwidth_gb_s > 0.0);
        assert!(hw.benchmark.cpu_fp32_gflops > 0.0);
        assert!(!hw.capacity_matrix.is_empty());
        assert!(!hw.live_runtimes.is_empty());
    }
}
