//! Focused cross-platform native desktop GUI for llms-drive-analyzer (eframe / egui).

use crate::ai::{
    run_audit_with_progress, sync_drift_file, AiAuditBundle, AiScanProgress, DiagSeverity,
    OverlapKind,
};
use crate::hardware::{probe_hardware_and_capacity, HardwareReport};
use crate::updater::{self, UpdateCheckOutcome};
use anyhow::Result;
use eframe::egui::{self, Color32, CornerRadius, RichText, Stroke};
use parking_lot::Mutex;
use std::path::Path;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

const ACCENT: Color32 = Color32::from_rgb(96, 165, 250);
const GREEN: Color32 = Color32::from_rgb(52, 211, 153);
const AMBER: Color32 = Color32::from_rgb(251, 191, 36);
const ROSE: Color32 = Color32::from_rgb(251, 113, 133);
const PURPLE: Color32 = Color32::from_rgb(167, 139, 250);
const CARD_BG: Color32 = Color32::from_rgb(19, 24, 34);
const CARD_BG_2: Color32 = Color32::from_rgb(23, 29, 41);
const BORDER: Color32 = Color32::from_rgb(36, 44, 60);
const MUTED: Color32 = Color32::from_rgb(148, 163, 184);

fn open_in_file_manager(path: &str) {
    let target = Path::new(path).parent().unwrap_or_else(|| Path::new(path));
    #[cfg(windows)]
    {
        let _ = std::process::Command::new("explorer").arg(target).spawn();
    }
    #[cfg(target_os = "macos")]
    {
        let _ = std::process::Command::new("open").arg(target).spawn();
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let _ = std::process::Command::new("xdg-open").arg(target).spawn();
    }
}

pub fn run_native_gui() -> Result<()> {
    let viewport = egui::ViewportBuilder::default()
        .with_title("LLMs Drive Analyzer")
        .with_inner_size([1280.0, 820.0])
        .with_min_inner_size([880.0, 560.0]);

    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };

    eframe::run_native(
        "LLMs Drive Analyzer",
        options,
        Box::new(|cc| {
            let mut visuals = egui::Visuals::dark();
            visuals.panel_fill = Color32::from_rgb(13, 17, 23);
            visuals.window_fill = Color32::from_rgb(20, 25, 35);
            visuals.extreme_bg_color = Color32::from_rgb(9, 12, 17);
            cc.egui_ctx.set_visuals(visuals);
            Ok(Box::new(LlmsAnalyzerApp::default()))
        }),
    )
    .map_err(|e| anyhow::anyhow!("eframe error: {}", e))
}

struct LlmsAnalyzerApp {
    bundle: Option<AiAuditBundle>,
    hardware: Option<HardwareReport>,
    scanning: Arc<Mutex<bool>>,
    scan_progress: Arc<AiScanProgress>,
    ready: Arc<Mutex<Option<AiAuditBundle>>>,
    hw_running: Arc<Mutex<bool>>,
    hw_ready: Arc<Mutex<Option<HardwareReport>>>,
    update_msg: Arc<Mutex<Option<(String, bool)>>>,
    subtab: usize,
    filter: String,
    banner: Option<(String, bool)>,
}

impl Default for LlmsAnalyzerApp {
    fn default() -> Self {
        updater::cleanup_stale_backup_exe();
        Self {
            bundle: None,
            hardware: None,
            scanning: Arc::new(Mutex::new(false)),
            scan_progress: Arc::new(AiScanProgress::default()),
            ready: Arc::new(Mutex::new(None)),
            hw_running: Arc::new(Mutex::new(false)),
            hw_ready: Arc::new(Mutex::new(None)),
            update_msg: Arc::new(Mutex::new(None)),
            subtab: 0,
            filter: String::new(),
            banner: None,
        }
    }
}

impl LlmsAnalyzerApp {
    fn start_scan(&mut self, deep: bool) {
        let mut running = self.scanning.lock();
        if *running {
            return;
        }
        *running = true;
        drop(running);

        let scanning_flag = Arc::clone(&self.scanning);
        let progress = Arc::clone(&self.scan_progress);
        let ready_slot = Arc::clone(&self.ready);
        std::thread::spawn(move || {
            let bundle = run_audit_with_progress(deep, &[], Some(&progress));
            *ready_slot.lock() = Some(bundle);
            *scanning_flag.lock() = false;
        });
    }

    fn start_update_check(&self) {
        let slot = Arc::clone(&self.update_msg);
        std::thread::spawn(move || {
            let msg = match updater::check_for_update() {
                Ok(UpdateCheckOutcome::UpdateAvailable(info)) => (
                    format!(
                        "Update available: v{} -> v{} ({})",
                        updater::CURRENT_VERSION,
                        info.version,
                        info.html_url
                    ),
                    false,
                ),
                Ok(UpdateCheckOutcome::UpToDate { latest_version }) => (
                    format!("Up to date (v{})", latest_version),
                    false,
                ),
                Err(e) => (format!("Update check failed: {}", e), true),
            };
            *slot.lock() = Some(msg);
        });
    }

    fn poll_scan(&mut self) {
        if let Some(bundle) = self.ready.lock().take() {
            self.bundle = Some(bundle);
        }
        if let Some(hw) = self.hw_ready.lock().take() {
            self.hardware = Some(hw);
        }
        if let Some(upd) = self.update_msg.lock().take() {
            self.banner = Some(upd);
        }
    }

    fn start_hardware_probe(&mut self) {
        let mut running = self.hw_running.lock();
        if *running {
            return;
        }
        *running = true;
        drop(running);

        let flag = Arc::clone(&self.hw_running);
        let slot = Arc::clone(&self.hw_ready);
        std::thread::spawn(move || {
            let report = probe_hardware_and_capacity();
            *slot.lock() = Some(report);
            *flag.lock() = false;
        });
    }
}

impl eframe::App for LlmsAnalyzerApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.poll_scan();
        let is_scanning = *self.scanning.lock();
        let is_hw_running = *self.hw_running.lock();
        if is_scanning || is_hw_running {
            ui.ctx().request_repaint_after(Duration::from_millis(120));
        }

        egui::CentralPanel::default().show(ui, |ui| {
            if let Some((msg, is_err)) = &self.banner {
                let color = if *is_err { ROSE } else { GREEN };
                ui.label(RichText::new(msg).color(color).strong());
                ui.add_space(6.0);
            }

            egui::Frame::new()
                .fill(CARD_BG)
                .stroke(Stroke::new(1.0, BORDER))
                .corner_radius(CornerRadius::same(8))
                .inner_margin(egui::Margin::same(12))
                .show(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new("LLMs Drive Analyzer").strong().size(18.0));
                        ui.add_space(12.0);
                        if ui
                            .add_enabled(!is_scanning, egui::Button::new("Scan AI (Normal)"))
                            .clicked()
                        {
                            self.start_scan(false);
                        }
                        if ui
                            .add_enabled(!is_scanning, egui::Button::new("Deep Scan (All Drives)"))
                            .clicked()
                        {
                            self.start_scan(true);
                        }
                        if ui.button("Check Update").clicked() {
                            self.start_update_check();
                        }
                        if is_scanning {
                            ui.spinner();
                            let phase = self.scan_progress.phase.lock().clone();
                            let dirs = self.scan_progress.scanned_dirs.load(Ordering::Relaxed);
                            let files = self.scan_progress.scanned_files.load(Ordering::Relaxed);
                            let arts = self.scan_progress.artifacts_found.load(Ordering::Relaxed);
                            let secs = self.scan_progress.elapsed_secs();
                            ui.label(
                                RichText::new(format!(
                                    "[{}] {} dirs | {} files | {} artifacts | {:.1}s",
                                    phase, dirs, files, arts, secs
                                ))
                                .color(ACCENT),
                            );
                        }
                    });

                    if let Some(bundle) = &self.bundle {
                        let rep = &bundle.scan;
                        ui.add_space(6.0);
                        ui.label(
                            RichText::new(format!(
                                "Mode: {} | Artifacts: {} | Est. Tokens: {} | Time: {:.2}s",
                                rep.mode, rep.total_artifacts, rep.total_tokens_est, rep.scan_seconds
                            ))
                            .color(MUTED),
                        );

                        if rep.offer_deep_scan && !is_scanning {
                            ui.add_space(8.0);
                            egui::Frame::new()
                                .fill(CARD_BG_2)
                                .stroke(Stroke::new(1.0, ACCENT))
                                .corner_radius(CornerRadius::same(6))
                                .inner_margin(egui::Margin::same(8))
                                .show(ui, |ui| {
                                    ui.horizontal_wrapped(|ui| {
                                        ui.label(
                                            RichText::new(
                                                "Normal scan complete. Search non-standard locations across all drives?",
                                            )
                                            .color(ACCENT),
                                        );
                                        if ui.button("Run Deep Scan Now").clicked() {
                                            self.start_scan(true);
                                        }
                                    });
                                });
                        }
                    }
                });

            ui.add_space(10.0);

            let art_count = self.bundle.as_ref().map(|b| b.scan.total_artifacts).unwrap_or(0);
            let doc_count = self
                .bundle
                .as_ref()
                .map(|b| b.doctor.errors + b.doctor.warnings + b.doctor.infos)
                .unwrap_or(0);
            let drift_count = self
                .bundle
                .as_ref()
                .map(|b| b.multi_harness.total_groups)
                .unwrap_or(0);

            ui.horizontal(|ui| {
                for (idx, label) in [
                    (0, format!("Artifacts ({})", art_count)),
                    (1, format!("Config Doctor ({})", doc_count)),
                    (2, format!("Multi-Harness & Drift ({})", drift_count)),
                    (3, "Hardware & Capacity".to_string()),
                ] {
                    if ui.selectable_label(self.subtab == idx, label).clicked() {
                        self.subtab = idx;
                    }
                }
                ui.add_space(12.0);
                ui.add(
                    egui::TextEdit::singleline(&mut self.filter)
                        .hint_text("Filter by harness, kind, path...")
                        .desired_width(260.0),
                );
            });

            ui.add_space(8.0);
            let q = self.filter.trim().to_lowercase();

            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| match self.subtab {
                    0 => render_artifacts(ui, self.bundle.as_ref(), &q),
                    1 => render_doctor(ui, self.bundle.as_ref(), &q),
                    2 => {
                        if let Some((src, dst)) = render_drift(ui, self.bundle.as_ref(), &q) {
                            match sync_drift_file(Path::new(&src), Path::new(&dst)) {
                                Ok(()) => {
                                    self.banner = Some((format!("Synced {} -> {}", src, dst), false));
                                    self.start_scan(false);
                                }
                                Err(e) => {
                                    self.banner = Some((format!("Sync failed: {}", e), true));
                                }
                            }
                        }
                    }
                    _ => {
                        ui.horizontal(|ui| {
                            if ui
                                .add_enabled(
                                    !is_hw_running,
                                    egui::Button::new("Run Hardware Profile & Benchmark (~300ms)"),
                                )
                                .clicked()
                            {
                                self.start_hardware_probe();
                            }
                            if is_hw_running {
                                ui.spinner();
                                ui.label(RichText::new("Benchmarking hardware...").color(ACCENT));
                            }
                        });
                        ui.add_space(8.0);
                        render_hardware(ui, self.hardware.as_ref());
                    }
                });
        });
    }
}

fn render_artifacts(ui: &mut egui::Ui, bundle: Option<&AiAuditBundle>, q: &str) {
    let Some(bundle) = bundle else {
        ui.label(RichText::new("Click 'Scan AI (Normal)' or 'Deep Scan (All Drives)' to start.").color(MUTED));
        return;
    };
    for a in &bundle.scan.artifacts {
        if !q.is_empty()
            && !a.path.to_lowercase().contains(q)
            && !a.harness.as_str().to_lowercase().contains(q)
            && !a.kind.as_str().to_lowercase().contains(q)
            && !a.canonical_name.to_lowercase().contains(q)
        {
            continue;
        }
        egui::Frame::new()
            .fill(CARD_BG)
            .stroke(Stroke::new(1.0, BORDER))
            .corner_radius(CornerRadius::same(6))
            .inner_margin(egui::Margin::same(8))
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new(&a.canonical_name).strong());
                    ui.label(RichText::new(a.harness.as_str()).color(ACCENT).small());
                    ui.label(RichText::new(a.kind.as_str()).color(PURPLE).small());
                    ui.label(RichText::new(a.scope.as_str()).color(GREEN).small());
                    if a.is_symlink {
                        ui.label(RichText::new("[SYMLINK]").color(AMBER).small());
                    }
                    ui.label(RichText::new(format!("~{} tok", a.tokens_est)).color(MUTED).small());
                    if ui.small_button("Open").clicked() {
                        open_in_file_manager(&a.path);
                    }
                });
                ui.label(RichText::new(&a.path).monospace().small().color(MUTED));
            });
        ui.add_space(4.0);
    }
}

fn render_doctor(ui: &mut egui::Ui, bundle: Option<&AiAuditBundle>, q: &str) {
    let Some(bundle) = bundle else {
        ui.label(RichText::new("Run a scan first to view Config Doctor diagnostics.").color(MUTED));
        return;
    };
    if bundle.doctor.diagnostics.is_empty() {
        ui.label(RichText::new("No configuration issues detected.").color(GREEN));
        return;
    }
    for d in &bundle.doctor.diagnostics {
        if !q.is_empty()
            && !d.path.to_lowercase().contains(q)
            && !d.rule_id.to_lowercase().contains(q)
            && !d.message.to_lowercase().contains(q)
        {
            continue;
        }
        let sev_color = match d.severity {
            DiagSeverity::Error => ROSE,
            DiagSeverity::Warning => AMBER,
            DiagSeverity::Info => ACCENT,
        };
        egui::Frame::new()
            .fill(CARD_BG)
            .stroke(Stroke::new(1.0, BORDER))
            .corner_radius(CornerRadius::same(6))
            .inner_margin(egui::Margin::same(8))
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new(d.severity.as_str()).color(sev_color).strong());
                    ui.label(RichText::new(&d.rule_id).monospace().small());
                    ui.label(RichText::new(&d.harness).color(MUTED).small());
                });
                ui.label(&d.message);
                ui.label(RichText::new(format!("Fix: {}", d.suggested_fix)).color(GREEN).small());
                ui.label(RichText::new(&d.path).monospace().small().color(MUTED));
            });
        ui.add_space(4.0);
    }
}

fn render_drift(ui: &mut egui::Ui, bundle: Option<&AiAuditBundle>, q: &str) -> Option<(String, String)> {
    let Some(bundle) = bundle else {
        ui.label(RichText::new("Run a scan first to view Multi-Harness & Drift analysis.").color(MUTED));
        return None;
    };
    if bundle.multi_harness.groups.is_empty() {
        ui.label(RichText::new("No multi-harness overlaps or drift detected.").color(GREEN));
        return None;
    }
    let mut sync_req = None;
    for g in &bundle.multi_harness.groups {
        if !q.is_empty()
            && !g.canonical_name.to_lowercase().contains(q)
            && !g.harnesses.join(" ").to_lowercase().contains(q)
        {
            continue;
        }
        let badge_color = match g.overlap_kind {
            OverlapKind::DriftedMultiHarness => ROSE,
            OverlapKind::PrecedenceShadow => AMBER,
            OverlapKind::MirroredMultiHarness => ACCENT,
            OverlapKind::MultiProjectCopy => PURPLE,
            OverlapKind::SymlinkedMultiHarness => GREEN,
        };
        egui::Frame::new()
            .fill(CARD_BG)
            .stroke(Stroke::new(1.0, BORDER))
            .corner_radius(CornerRadius::same(6))
            .inner_margin(egui::Margin::same(10))
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new(&g.canonical_name).strong());
                    ui.label(RichText::new(g.overlap_kind.as_str()).color(badge_color).small());
                    ui.label(RichText::new(g.harnesses.join(", ")).color(MUTED).small());
                });
                ui.label(&g.recommendation);
                for p in &g.paths {
                    ui.label(RichText::new(p).monospace().small().color(MUTED));
                }
                if g.overlap_kind == OverlapKind::DriftedMultiHarness && g.paths.len() >= 2 {
                    if ui.small_button("Sync Newest -> Oldest").clicked() {
                        sync_req = Some((g.paths[0].clone(), g.paths[g.paths.len() - 1].clone()));
                    }
                    if !g.diff_lines.is_empty() {
                        ui.collapsing("Show git diff", |ui| {
                            for dl in &g.diff_lines {
                                let color = match dl.tag.as_str() {
                                    "+" => GREEN,
                                    "-" => ROSE,
                                    _ => MUTED,
                                };
                                ui.label(
                                    RichText::new(format!("{}{}", dl.tag, dl.text.trim_end_matches('\n')))
                                        .monospace()
                                        .small()
                                        .color(color),
                                );
                            }
                        });
                    }
                }
            });
        ui.add_space(6.0);
    }
    sync_req
}

fn render_hardware(ui: &mut egui::Ui, hw: Option<&HardwareReport>) {
    let Some(hw) = hw else {
        ui.label(
            RichText::new("Click 'Run Hardware Profile & Benchmark' to measure CPU, RAM, GPU/VRAM, live local runtimes, and LLM parameter capacity.")
                .color(MUTED),
        );
        return;
    };

    egui::Frame::new()
        .fill(CARD_BG)
        .stroke(Stroke::new(1.0, BORDER))
        .corner_radius(CornerRadius::same(6))
        .inner_margin(egui::Margin::same(10))
        .show(ui, |ui| {
            ui.label(RichText::new(format!("{} ({}) - {}", hw.os, hw.arch, hw.cpu_brand)).strong());
            ui.label(
                RichText::new(format!(
                    "Threads: {} | RAM: {:.1} / {:.1} GB available",
                    hw.logical_cores, hw.ram_available_gb, hw.ram_total_gb
                ))
                .color(MUTED),
            );
            ui.label(
                RichText::new(format!(
                    "Measured Benchmark ({}ms): RAM {:.1} GB/s | CPU {:.1} GFLOPS | Disk Cold {} MB/s | Disk Cached {} MB/s",
                    hw.benchmark.benchmark_ms,
                    hw.benchmark.ram_bandwidth_gb_s,
                    hw.benchmark.cpu_fp32_gflops,
                    hw.benchmark
                        .disk_cold_read_mb_s
                        .map(|v| format!("{:.0}", v))
                        .unwrap_or_else(|| "N/A".to_string()),
                    hw.benchmark
                        .disk_cached_read_mb_s
                        .map(|v| format!("{:.0}", v))
                        .unwrap_or_else(|| "N/A".to_string())
                ))
                .color(ACCENT),
            );
            for g in &hw.gpus {
                let vram = g
                    .vram_total_mb
                    .map(|mb| format!("{:.1} GB", mb as f64 / 1024.0))
                    .unwrap_or_else(|| "Unknown".to_string());
                ui.label(
                    RichText::new(format!("GPU: {} | VRAM: {} ({})", g.name, vram, g.source))
                        .color(GREEN),
                );
            }
        });

    ui.add_space(8.0);
    ui.label(RichText::new("Live Local LLM Runtimes").strong());
    ui.horizontal_wrapped(|ui| {
        for r in &hw.live_runtimes {
            let color = if r.running { GREEN } else { MUTED };
            let status = if r.running { "ON" } else { "OFF" };
            ui.label(RichText::new(format!("[{}] {}:{}", status, r.name, r.port)).color(color).small());
        }
    });

    ui.add_space(8.0);
    ui.label(RichText::new("Estimated Local Model Capacity (@ 8k context, Q4_K_M / Q6_K / Q8_0)").strong());
    for c in &hw.capacity_matrix {
        let color = match c.fit.as_str() {
            "GPU Full" => GREEN,
            "Hybrid GPU+RAM" => ACCENT,
            "CPU/RAM Only" => AMBER,
            _ => ROSE,
        };
        let speed = c
            .est_cpu_tok_s
            .map(|t| format!("~{:.1} tok/s (CPU/RAM)", t))
            .unwrap_or_else(|| "-".to_string());
        ui.label(
            RichText::new(format!(
                "{:>5.0}B {:<6} | weights {:>5.1} GB | total@8k {:>5.1} GB | {:<14} | {}",
                c.params_b, c.quant, c.est_weights_gb, c.est_total_gb_8k_ctx, c.fit, speed
            ))
            .monospace()
            .small()
            .color(color),
        );
    }
}
