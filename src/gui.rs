//! Focused cross-platform native desktop GUI for llms-drive-analyzer (eframe / egui)
//! with OS theme awareness (System / Dark / Light), WCAG AA contrast palettes,
//! accessibility font scaling, live scan progress, and self-updater modal.

use crate::ai::{
    create_backup, delete_backup, export_okf_wiki, list_backups, render_summary_markdown,
    restore_backup, run_audit_with_progress, sync_drift_file, AiAuditBundle, AiScanProgress,
    BackupEntry, DiagSeverity, OverlapKind,
};
use crate::hardware::{probe_hardware_and_capacity, HardwareReport};
use crate::llm::{request_ecosystem_advice, LlmRequest};
use crate::updater::{self, ReleaseInfo, UpdateCheckOutcome, UpdateInstallState};
use anyhow::Result;
use eframe::egui::{self, Color32, CornerRadius, RichText, Stroke};
use parking_lot::Mutex;
use std::path::Path;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NavPage {
    Artifacts,
    Doctor,
    Drift,
    Hardware,
    Advisor,
    Backups,
    Settings,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ThemeMode {
    System,
    Dark,
    Light,
}

#[derive(Clone, Copy)]
struct Palette {
    accent: Color32,
    green: Color32,
    amber: Color32,
    rose: Color32,
    purple: Color32,
    card_bg: Color32,
    card_bg_2: Color32,
    border: Color32,
    muted: Color32,
}

impl Palette {
    fn for_dark_mode(dark: bool) -> Self {
        if dark {
            Self {
                accent: Color32::from_rgb(96, 165, 250),
                green: Color32::from_rgb(52, 211, 153),
                amber: Color32::from_rgb(251, 191, 36),
                rose: Color32::from_rgb(251, 113, 133),
                purple: Color32::from_rgb(167, 139, 250),
                card_bg: Color32::from_rgb(19, 24, 34),
                card_bg_2: Color32::from_rgb(23, 29, 41),
                border: Color32::from_rgb(45, 55, 74),
                muted: Color32::from_rgb(156, 172, 194),
            }
        } else {
            // High-contrast WCAG AA Light palette
            Self {
                accent: Color32::from_rgb(29, 78, 216),
                green: Color32::from_rgb(4, 120, 87),
                amber: Color32::from_rgb(180, 83, 9),
                rose: Color32::from_rgb(190, 18, 60),
                purple: Color32::from_rgb(109, 40, 217),
                card_bg: Color32::from_rgb(248, 250, 252),
                card_bg_2: Color32::from_rgb(239, 246, 255),
                border: Color32::from_rgb(203, 213, 225),
                muted: Color32::from_rgb(71, 85, 105),
            }
        }
    }
}

fn load_app_icon() -> Option<egui::IconData> {
    eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon.png")).ok()
}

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
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("LLMs Drive Analyzer")
        .with_inner_size([1280.0, 820.0])
        .with_min_inner_size([880.0, 560.0]);
    if let Some(icon) = load_app_icon() {
        viewport = viewport.with_icon(icon);
    }

    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };

    eframe::run_native(
        "LLMs Drive Analyzer",
        options,
        Box::new(|cc| {
            cc.egui_ctx.all_styles_mut(|style| {
                style.spacing.button_padding = egui::vec2(10.0, 6.0);
                style.spacing.item_spacing = egui::vec2(8.0, 8.0);
            });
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
    update_check_out: Arc<Mutex<Option<std::result::Result<UpdateCheckOutcome, String>>>>,
    available_update: Option<ReleaseInfo>,
    update_install: Arc<Mutex<UpdateInstallState>>,
    llm_provider: String,
    llm_endpoint: String,
    llm_model: String,
    llm_api_key: String,
    llm_goal: String,
    llm_running: Arc<Mutex<bool>>,
    llm_ready: Arc<Mutex<Option<std::result::Result<String, String>>>>,
    llm_advice: Option<String>,
    backups: Vec<BackupEntry>,
    theme_mode: ThemeMode,
    ui_scale: f32,
    scan_deep: bool,
    page: NavPage,
    filter: String,
    visible_limit: usize,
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
            update_check_out: Arc::new(Mutex::new(None)),
            available_update: None,
            update_install: Arc::new(Mutex::new(UpdateInstallState::default())),
            llm_provider: "ollama".to_string(),
            llm_endpoint: "http://localhost:11434/v1/chat/completions".to_string(),
            llm_model: "qwen2.5:14b".to_string(),
            llm_api_key: String::new(),
            llm_goal: "Fix Config Doctor errors, resolve multi-harness drift safely, and recommend optimal local LLMs for my hardware.".to_string(),
            llm_running: Arc::new(Mutex::new(false)),
            llm_ready: Arc::new(Mutex::new(None)),
            llm_advice: None,
            backups: list_backups(),
            theme_mode: ThemeMode::System,
            ui_scale: 1.0,
            scan_deep: false,
            page: NavPage::Artifacts,
            filter: String::new(),
            visible_limit: 150,
            banner: None,
        }
    }
}

impl LlmsAnalyzerApp {
    fn start_scan(&mut self, deep: bool) {
        if !matches!(self.page, NavPage::Artifacts | NavPage::Doctor | NavPage::Drift) {
            self.page = NavPage::Artifacts;
        }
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
        let slot = Arc::clone(&self.update_check_out);
        std::thread::spawn(move || {
            let res = updater::check_for_update().map_err(|e| e.to_string());
            *slot.lock() = Some(res);
        });
    }

    fn poll_background(&mut self) {
        if let Some(bundle) = self.ready.lock().take() {
            self.bundle = Some(bundle);
        }
        if let Some(hw) = self.hw_ready.lock().take() {
            self.hardware = Some(hw);
        }
        if let Some(res) = self.llm_ready.lock().take() {
            match res {
                Ok(text) => self.llm_advice = Some(text),
                Err(e) => self.banner = Some((format!("LLM request failed: {}", e), true)),
            }
        }
        if let Some(res) = self.update_check_out.lock().take() {
            match res {
                Ok(UpdateCheckOutcome::UpdateAvailable(info)) => {
                    self.available_update = Some(info);
                }
                Ok(UpdateCheckOutcome::UpToDate { latest_version }) => {
                    self.banner = Some((format!("Up to date (v{})", latest_version), false));
                }
                Err(e) => {
                    self.banner = Some((format!("Update check failed: {}", e), true));
                }
            }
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

    fn start_llm_advice(&mut self) {
        let Some(bundle) = self.bundle.clone() else {
            self.banner = Some(("Run an AI scan first before asking the LLM advisor.".to_string(), true));
            return;
        };
        let mut running = self.llm_running.lock();
        if *running {
            return;
        }
        *running = true;
        drop(running);

        let hw = self.hardware.clone();
        let req = LlmRequest {
            provider: self.llm_provider.clone(),
            endpoint: self.llm_endpoint.clone(),
            model: self.llm_model.clone(),
            api_key: (!self.llm_api_key.trim().is_empty()).then(|| self.llm_api_key.clone()),
            goal: self.llm_goal.clone(),
        };
        let flag = Arc::clone(&self.llm_running);
        let slot = Arc::clone(&self.llm_ready);
        std::thread::spawn(move || {
            let res = request_ecosystem_advice(&bundle, hw.as_ref(), &req)
                .map(|r| r.advice_markdown)
                .map_err(|e| e.to_string());
            *slot.lock() = Some(res);
            *flag.lock() = false;
        });
    }

    fn apply_theme_and_scale(&self, ctx: &egui::Context) -> Palette {
        ctx.set_zoom_factor(self.ui_scale);
        match self.theme_mode {
            ThemeMode::System => ctx.set_theme(egui::ThemePreference::System),
            ThemeMode::Dark => ctx.set_theme(egui::ThemePreference::Dark),
            ThemeMode::Light => ctx.set_theme(egui::ThemePreference::Light),
        }
        let is_dark = ctx.theme() == egui::Theme::Dark;
        Palette::for_dark_mode(is_dark)
    }
}

impl eframe::App for LlmsAnalyzerApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.poll_background();
        let pal = self.apply_theme_and_scale(ui.ctx());

        let is_scanning = *self.scanning.lock();
        let is_hw_running = *self.hw_running.lock();
        let is_llm_running = *self.llm_running.lock();
        let inst_ready = self.update_install.lock().ready_to_exit;
        if inst_ready {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }
        if is_scanning || is_hw_running || is_llm_running || self.update_install.lock().running {
            ui.ctx().request_repaint_after(Duration::from_millis(120));
        }

        if let Some((msg, is_err)) = self.banner.clone() {
            let mut dismiss = false;
            egui::Area::new(ui.make_persistent_id("status_toast"))
                .anchor(egui::Align2::RIGHT_BOTTOM, egui::vec2(-16.0, -16.0))
                .show(ui.ctx(), |ui| {
                    egui::Frame::new()
                        .fill(pal.card_bg_2)
                        .stroke(Stroke::new(1.0, if is_err { pal.rose } else { pal.green }))
                        .corner_radius(CornerRadius::same(8))
                        .inner_margin(egui::Margin::symmetric(12, 8))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                let color = if is_err { pal.rose } else { pal.green };
                                ui.label(RichText::new(&msg).color(color).strong());
                                if ui.small_button("Dismiss").clicked() {
                                    dismiss = true;
                                }
                            });
                        });
                });
            if dismiss {
                self.banner = None;
            }
        }

        let art_count = self.bundle.as_ref().map(|b| b.scan.total_artifacts).unwrap_or(0);
        let doc_errors = self.bundle.as_ref().map(|b| b.doctor.errors).unwrap_or(0);
        let doc_total = self
            .bundle
            .as_ref()
            .map(|b| b.doctor.errors + b.doctor.warnings + b.doctor.infos)
            .unwrap_or(0);
        let drift_count = self
            .bundle
            .as_ref()
            .map(|b| b.multi_harness.drifted_count)
            .unwrap_or(0);

        // Left Sidebar Navigation (clean domain separation)
        egui::Panel::left("nav_sidebar")
            .exact_size(220.0)
            .frame(
                egui::Frame::new()
                    .fill(pal.card_bg)
                    .stroke(Stroke::new(1.0, pal.border))
                    .inner_margin(egui::Margin::same(12)),
            )
            .show(ui, |ui| {
                ui.label(RichText::new("LLMs Drive Analyzer").strong().size(16.0));
                ui.label(
                    RichText::new(format!("v{}", updater::CURRENT_VERSION))
                        .small()
                        .color(pal.muted),
                );
                ui.add_space(10.0);

                ui.horizontal(|ui| {
                    ui.selectable_value(&mut self.scan_deep, false, "Quick");
                    ui.selectable_value(&mut self.scan_deep, true, "Deep (All Drives)");
                });
                ui.add_space(4.0);
                let scan_btn = egui::Button::new(
                    RichText::new(if is_scanning { "Scanning..." } else { "Run AI Scan" })
                        .color(Color32::WHITE)
                        .strong(),
                )
                .fill(pal.accent)
                .min_size(egui::vec2(194.0, 32.0));
                if ui.add_enabled(!is_scanning, scan_btn).clicked() {
                    self.start_scan(self.scan_deep);
                }

                ui.add_space(16.0);
                ui.label(RichText::new("AUDIT RESULTS").small().strong().color(pal.muted));
                ui.add_space(4.0);
                for (p, label) in [
                    (NavPage::Artifacts, format!("Artifacts ({})", art_count)),
                    (NavPage::Doctor, format!("Config Doctor ({})", doc_total)),
                    (NavPage::Drift, format!("Multi-Harness ({})", drift_count)),
                ] {
                    if ui.selectable_label(self.page == p, label).clicked() {
                        self.page = p;
                        self.visible_limit = 150;
                    }
                }

                ui.add_space(14.0);
                ui.label(RichText::new("SYSTEM").small().strong().color(pal.muted));
                ui.add_space(4.0);
                if ui
                    .selectable_label(self.page == NavPage::Hardware, "Hardware & Capacity")
                    .clicked()
                {
                    self.page = NavPage::Hardware;
                }
                if ui
                    .selectable_label(self.page == NavPage::Advisor, "AI Advisor (LLM)")
                    .clicked()
                {
                    self.page = NavPage::Advisor;
                }
                if ui
                    .selectable_label(
                        self.page == NavPage::Backups,
                        format!("Backups & Restore ({})", self.backups.len()),
                    )
                    .clicked()
                {
                    self.backups = list_backups();
                    self.page = NavPage::Backups;
                }
                if ui
                    .selectable_label(self.page == NavPage::Settings, "Settings & Updates")
                    .clicked()
                {
                    self.page = NavPage::Settings;
                }
            });

        egui::CentralPanel::default().show(ui, |ui| {
            // Top Live Scan Progress Strip (full-width, clean, right where the user looks)
            if is_scanning {
                egui::Frame::new()
                    .fill(pal.card_bg_2)
                    .stroke(Stroke::new(1.0, pal.accent))
                    .corner_radius(CornerRadius::same(8))
                    .inner_margin(egui::Margin::symmetric(14, 10))
                    .show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        let phase = self.scan_progress.phase.lock().clone();
                        let dirs = self.scan_progress.scanned_dirs.load(Ordering::Relaxed);
                        let files = self.scan_progress.scanned_files.load(Ordering::Relaxed);
                        let arts = self.scan_progress.artifacts_found.load(Ordering::Relaxed);
                        let secs = self.scan_progress.elapsed_secs();
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label(RichText::new(phase).color(pal.accent).strong());
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                ui.label(
                                    RichText::new(format!(
                                        "{} dirs · {} files · {} artifacts · {:.1}s",
                                        dirs, files, arts, secs
                                    ))
                                    .monospace()
                                    .small()
                                    .color(pal.muted),
                                );
                            });
                        });
                        ui.add_space(6.0);
                        ui.add(egui::ProgressBar::new(0.5).animate(true).desired_height(6.0));
                    });
                ui.add_space(10.0);
            }
            // KPI Summary Strip + Contextual Export Bar
            let is_audit_page =
                matches!(self.page, NavPage::Artifacts | NavPage::Doctor | NavPage::Drift);
            if is_audit_page {
                if let Some(bundle) = &self.bundle {
                ui.horizontal_wrapped(|ui| {
                    kpi_card(ui, "ARTIFACTS", &bundle.scan.total_artifacts.to_string(), pal.accent, pal);
                    kpi_card(
                        ui,
                        "EST. TOKENS",
                        &format!("~{}k", bundle.scan.total_tokens_est / 1000),
                        pal.purple,
                        pal,
                    );
                    kpi_card(
                        ui,
                        "DOCTOR ERRORS",
                        &doc_errors.to_string(),
                        if doc_errors > 0 { pal.rose } else { pal.green },
                        pal,
                    );
                    kpi_card(
                        ui,
                        "DRIFTED GROUPS",
                        &drift_count.to_string(),
                        if drift_count > 0 { pal.amber } else { pal.green },
                        pal,
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button("Export OKF Wiki").clicked() {
                            let out_dir = dirs::data_local_dir()
                                .unwrap_or_else(std::env::temp_dir)
                                .join("llms-drive-analyzer")
                                .join("ai-wiki");
                            match export_okf_wiki(&out_dir, bundle, self.hardware.as_ref()) {
                                Ok(p) => {
                                    let p_str = p.to_string_lossy().into_owned();
                                    ui.ctx().copy_text(p_str.clone());
                                    self.banner = Some((
                                        format!("Exported OKF Wiki to {} (path copied)", p_str),
                                        false,
                                    ));
                                }
                                Err(e) => {
                                    self.banner = Some((format!("Wiki export failed: {}", e), true));
                                }
                            }
                        }
                        if ui.button("Copy Result").clicked() {
                            let md = render_summary_markdown(bundle, self.hardware.as_ref());
                            ui.ctx().copy_text(md);
                            self.banner = Some((
                                "Copied audit summary (Markdown) to clipboard.".to_string(),
                                false,
                            ));
                        }
                    });
                });

                if bundle.scan.offer_deep_scan && !is_scanning {
                    ui.add_space(6.0);
                    egui::Frame::new()
                        .fill(pal.card_bg_2)
                        .stroke(Stroke::new(1.0, pal.accent))
                        .corner_radius(CornerRadius::same(6))
                        .inner_margin(egui::Margin::symmetric(10, 6))
                        .show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            ui.horizontal_wrapped(|ui| {
                                ui.label(
                                    RichText::new(
                                        "Normal scan complete. Search non-standard locations across all drives?",
                                    )
                                    .color(pal.accent),
                                );
                                if ui.small_button("Run Deep Scan Now").clicked() {
                                    self.start_scan(true);
                                }
                            });
                        });
                }
                ui.add_space(8.0);
            }

            }

            if is_audit_page && self.bundle.is_some() {
                ui.horizontal(|ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut self.filter)
                            .hint_text("Filter by harness, kind, rule, or path...")
                            .desired_width(320.0),
                    );
                });
                ui.add_space(8.0);
            }

            let q = self.filter.trim().to_lowercase();

            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| match self.page {
                    NavPage::Artifacts => {
                        render_artifacts(ui, self.bundle.as_ref(), &q, &mut self.visible_limit, pal)
                    }
                    NavPage::Doctor => render_doctor(ui, self.bundle.as_ref(), &q, pal),
                    NavPage::Drift => {
                        if let Some((src, dst)) = render_drift(ui, self.bundle.as_ref(), &q, pal) {
                            let dst_p = Path::new(&dst);
                            let _ = create_backup(dst_p, "gui", &format!("Sync from {}", src));
                            match sync_drift_file(Path::new(&src), dst_p) {
                                Ok(()) => {
                                    self.backups = list_backups();
                                    self.banner = Some((
                                        format!(
                                            "Synced {} -> {} (backup saved in Backups & Restore)",
                                            src, dst
                                        ),
                                        false,
                                    ));
                                    self.start_scan(false);
                                }
                                Err(e) => {
                                    self.banner = Some((format!("Sync failed: {}", e), true));
                                }
                            }
                        }
                    }
                    NavPage::Hardware => {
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
                                ui.label(RichText::new("Benchmarking hardware...").color(pal.accent));
                            }
                        });
                        ui.add_space(8.0);
                        render_hardware(ui, self.hardware.as_ref(), pal);
                    }
                    NavPage::Advisor => {
                        egui::Frame::new()
                            .fill(pal.card_bg)
                            .stroke(Stroke::new(1.0, pal.border))
                            .corner_radius(CornerRadius::same(8))
                            .inner_margin(egui::Margin::same(14))
                            .show(ui, |ui| {
                                ui.set_min_width(ui.available_width());
                                ui.label(RichText::new("Connect LLM Advisor").strong().size(15.0));
                                ui.add_space(6.0);
                                ui.horizontal(|ui| {
                                    ui.label("Provider:");
                                    if ui.selectable_label(self.llm_provider == "ollama", "Ollama").clicked() {
                                        self.llm_provider = "ollama".to_string();
                                        self.llm_endpoint = "http://localhost:11434/v1/chat/completions".to_string();
                                        self.llm_model = "qwen2.5:14b".to_string();
                                    }
                                    if ui.selectable_label(self.llm_provider == "openai", "OpenAI-compatible").clicked() {
                                        self.llm_provider = "openai".to_string();
                                        self.llm_endpoint = "https://api.openai.com/v1/chat/completions".to_string();
                                        self.llm_model = "gpt-4o-mini".to_string();
                                    }
                                    if ui.selectable_label(self.llm_provider == "gemini", "Google Gemini").clicked() {
                                        self.llm_provider = "gemini".to_string();
                                        self.llm_endpoint = "https://generativelanguage.googleapis.com/v1beta".to_string();
                                        self.llm_model = "gemini-2.5-flash".to_string();
                                    }
                                });
                                ui.add_space(6.0);
                                ui.horizontal(|ui| {
                                    ui.label("Endpoint:");
                                    ui.add(egui::TextEdit::singleline(&mut self.llm_endpoint).desired_width(420.0));
                                });
                                ui.horizontal(|ui| {
                                    ui.label("Model:   ");
                                    ui.add(egui::TextEdit::singleline(&mut self.llm_model).desired_width(240.0));
                                });
                                if self.llm_provider != "ollama" {
                                    ui.horizontal(|ui| {
                                        ui.label("API Key: ");
                                        ui.add(
                                            egui::TextEdit::singleline(&mut self.llm_api_key)
                                                .password(true)
                                                .desired_width(320.0),
                                        );
                                    });
                                }
                                ui.add_space(6.0);
                                ui.label("Goal:");
                                ui.add(
                                    egui::TextEdit::multiline(&mut self.llm_goal)
                                        .desired_rows(2)
                                        .desired_width(f32::INFINITY),
                                );
                                ui.add_space(8.0);
                                ui.horizontal(|ui| {
                                    if ui
                                        .add_enabled(!is_llm_running, egui::Button::new("Analyze with LLM"))
                                        .clicked()
                                    {
                                        self.start_llm_advice();
                                    }
                                    if is_llm_running {
                                        ui.spinner();
                                        ui.label(RichText::new("Waiting for LLM response...").color(pal.accent));
                                    }
                                    if let Some(adv) = &self.llm_advice {
                                        if ui.small_button("Copy Advice").clicked() {
                                            ui.ctx().copy_text(adv.clone());
                                            self.banner = Some(("Copied LLM advice to clipboard.".to_string(), false));
                                        }
                                    }
                                });
                            });

                        if let Some(adv) = &self.llm_advice {
                            ui.add_space(10.0);
                            egui::Frame::new()
                                .fill(pal.card_bg)
                                .stroke(Stroke::new(1.0, pal.border))
                                .corner_radius(CornerRadius::same(8))
                                .inner_margin(egui::Margin::same(14))
                                .show(ui, |ui| {
                                    ui.set_min_width(ui.available_width());
                                    ui.label(RichText::new("LLM Recommendations").strong());
                                    ui.add_space(4.0);
                                    ui.label(adv);
                                });
                        }
                    }
                    NavPage::Backups => {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new("Backups & Restore").strong().size(16.0));
                            if ui.small_button("Refresh").clicked() {
                                self.backups = list_backups();
                            }
                        });
                        ui.label(
                            RichText::new(
                                "Every file modified by an AI agent (MCP) or by you in the GUI is automatically backed up here.",
                            )
                            .small()
                            .color(pal.muted),
                        );
                        ui.add_space(8.0);
                        if self.backups.is_empty() {
                            ui.label(RichText::new("No backups yet.").color(pal.muted));
                        } else {
                            let mut restore_item: Option<BackupEntry> = None;
                            let mut delete_item: Option<BackupEntry> = None;
                            for b in &self.backups {
                                egui::Frame::new()
                                    .fill(pal.card_bg)
                                    .stroke(Stroke::new(1.0, pal.border))
                                    .corner_radius(CornerRadius::same(6))
                                    .inner_margin(egui::Margin::same(10))
                                    .show(ui, |ui| {
                                        ui.set_min_width(ui.available_width());
                                        ui.horizontal(|ui| {
                                            ui.label(RichText::new(&b.id).strong());
                                            ui.label(
                                                RichText::new(format!(
                                                    "actor: {} · {} bytes · {}",
                                                    b.actor, b.size_bytes, b.reason
                                                ))
                                                .small()
                                                .color(pal.muted),
                                            );
                                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                                if ui.small_button("Delete Permanently").clicked() {
                                                    delete_item = Some(b.clone());
                                                }
                                                if ui.small_button("Restore").clicked() {
                                                    restore_item = Some(b.clone());
                                                }
                                            });
                                        });
                                        ui.label(RichText::new(&b.original_path).monospace().small().color(pal.muted));
                                    });
                                ui.add_space(4.0);
                            }
                            if let Some(entry) = restore_item {
                                match restore_backup(&entry) {
                                    Ok(()) => {
                                        self.banner = Some((format!("Restored {}", entry.original_path), false));
                                    }
                                    Err(e) => {
                                        self.banner = Some((format!("Restore failed: {}", e), true));
                                    }
                                }
                            }
                            if let Some(entry) = delete_item {
                                match delete_backup(&entry) {
                                    Ok(()) => {
                                        self.backups = list_backups();
                                        self.banner = Some((format!("Deleted backup {}", entry.id), false));
                                    }
                                    Err(e) => {
                                        self.banner = Some((format!("Delete failed: {}", e), true));
                                    }
                                }
                            }
                        }
                    }
                    NavPage::Settings => {
                        egui::Frame::new()
                            .fill(pal.card_bg)
                            .stroke(Stroke::new(1.0, pal.border))
                            .corner_radius(CornerRadius::same(8))
                            .inner_margin(egui::Margin::same(14))
                            .show(ui, |ui| {
                                ui.set_min_width(ui.available_width());
                                ui.label(RichText::new("Appearance").strong().size(15.0));
                                ui.add_space(4.0);
                                ui.horizontal(|ui| {
                                    ui.label("Theme:");
                                    ui.selectable_value(&mut self.theme_mode, ThemeMode::System, "OS System");
                                    ui.selectable_value(&mut self.theme_mode, ThemeMode::Dark, "Dark");
                                    ui.selectable_value(&mut self.theme_mode, ThemeMode::Light, "Light");
                                });

                                ui.add_space(12.0);
                                ui.separator();
                                ui.add_space(8.0);
                                ui.label(RichText::new("Accessibility").strong().size(15.0));
                                ui.add_space(4.0);
                                ui.horizontal(|ui| {
                                    ui.label("Text scale:");
                                    if ui.small_button("A-").clicked() {
                                        self.ui_scale = (self.ui_scale - 0.1).clamp(0.85, 1.5);
                                    }
                                    ui.label(format!("{}%", (self.ui_scale * 100.0).round() as i32));
                                    if ui.small_button("A+").clicked() {
                                        self.ui_scale = (self.ui_scale + 0.1).clamp(0.85, 1.5);
                                    }
                                    if ui.small_button("Reset").clicked() {
                                        self.ui_scale = 1.0;
                                    }
                                });

                                ui.add_space(12.0);
                                ui.separator();
                                ui.add_space(8.0);
                                ui.label(RichText::new("Updates").strong().size(15.0));
                                ui.add_space(4.0);
                                ui.horizontal(|ui| {
                                    ui.label(format!("Installed version: v{}", updater::CURRENT_VERSION));
                                    if ui.button("Check for Updates").clicked() {
                                        self.start_update_check();
                                    }
                                });
                            });
                    }
                });
        });

        // Self-Update Modal
        if let Some(rel) = self.available_update.clone() {
            let mut close_modal = false;
            egui::Window::new(format!("Update Available: v{}", rel.version))
                .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
                .collapsible(false)
                .resizable(false)
                .show(ui.ctx(), |ui| {
                    ui.label(format!(
                        "Current: v{} -> Latest: v{}",
                        updater::CURRENT_VERSION,
                        rel.version
                    ));
                    if !rel.body.is_empty() {
                        ui.add_space(6.0);
                        ui.label(RichText::new(&rel.body).small().color(pal.muted));
                    }
                    ui.add_space(10.0);
                    let st = self.update_install.lock().clone();
                    if st.running {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label(format!("[{}] {}", st.stage, st.message));
                        });
                    } else if let Some(err) = st.error {
                        ui.label(RichText::new(err).color(pal.rose));
                    }
                    ui.horizontal(|ui| {
                        if ui
                            .add_enabled(
                                !st.running,
                                egui::Button::new(if rel.uses_setup {
                                    "Open installer"
                                } else {
                                    "Install & Restart"
                                }),
                            )
                            .clicked()
                        {
                            updater::install_update_bg(rel.clone(), Arc::clone(&self.update_install));
                        }
                        if ui.button("Close").clicked() {
                            close_modal = true;
                        }
                    });
                });
            if close_modal {
                self.available_update = None;
            }
        }
    }
}

fn contains_ascii_ci(haystack: &str, needle_lower: &str) -> bool {
    let h = haystack.as_bytes();
    let n = needle_lower.as_bytes();
    if n.is_empty() {
        return true;
    }
    if n.len() > h.len() {
        return false;
    }
    h.windows(n.len())
        .any(|w| w.iter().zip(n).all(|(a, b)| a.to_ascii_lowercase() == *b))
}

fn render_artifacts(
    ui: &mut egui::Ui,
    bundle: Option<&AiAuditBundle>,
    q: &str,
    visible_limit: &mut usize,
    pal: Palette,
) {
    let Some(bundle) = bundle else {
        ui.add_space(40.0);
        ui.vertical_centered(|ui| {
            ui.label(RichText::new("No AI audit results yet").strong().size(16.0));
            ui.add_space(4.0);
            ui.label(
                RichText::new("Use 'Run AI Scan' in the sidebar to discover harnesses, MCPs, skills, rules, and drift.")
                    .color(pal.muted),
            );
        });
        return;
    };
    let mut matched = 0usize;
    let mut shown = 0usize;
    for a in &bundle.scan.artifacts {
        if !q.is_empty()
            && !contains_ascii_ci(&a.path, q)
            && !contains_ascii_ci(a.harness.as_str(), q)
            && !contains_ascii_ci(a.kind.as_str(), q)
            && !contains_ascii_ci(&a.canonical_name, q)
        {
            continue;
        }
        matched += 1;
        if shown >= *visible_limit {
            continue;
        }
        shown += 1;
        egui::Frame::new()
            .fill(pal.card_bg)
            .stroke(Stroke::new(1.0, pal.border))
            .corner_radius(CornerRadius::same(6))
            .inner_margin(egui::Margin::same(8))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.label(RichText::new(&a.canonical_name).strong());
                    let sym = if a.is_symlink { " · SYMLINK" } else { "" };
                    ui.label(
                        RichText::new(format!(
                            "{} · {} · {} · ~{} tok{}",
                            a.harness.as_str(),
                            a.kind.as_str(),
                            a.scope.as_str(),
                            a.tokens_est,
                            sym
                        ))
                        .small()
                        .color(pal.muted),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.small_button("Copy Path").clicked() {
                            ui.ctx().copy_text(a.path.clone());
                        }
                        if ui.small_button("Open").clicked() {
                            open_in_file_manager(&a.path);
                        }
                    });
                });
                ui.label(RichText::new(&a.path).monospace().small().color(pal.muted));
            });
        ui.add_space(4.0);
    }
    if matched > shown {
        ui.add_space(6.0);
        if ui
            .button(format!("Show more ({} of {} shown)", shown, matched))
            .clicked()
        {
            *visible_limit += 150;
        }
    }
}

fn render_doctor(ui: &mut egui::Ui, bundle: Option<&AiAuditBundle>, q: &str, pal: Palette) {
    let Some(bundle) = bundle else {
        ui.label(RichText::new("Run a scan first to view Config Doctor diagnostics.").color(pal.muted));
        return;
    };
    if bundle.doctor.diagnostics.is_empty() {
        ui.label(RichText::new("No configuration issues detected.").color(pal.green));
        return;
    }
    for d in &bundle.doctor.diagnostics {
        if !q.is_empty()
            && !contains_ascii_ci(&d.path, q)
            && !contains_ascii_ci(&d.rule_id, q)
            && !contains_ascii_ci(&d.message, q)
        {
            continue;
        }
        let sev_color = match d.severity {
            DiagSeverity::Error => pal.rose,
            DiagSeverity::Warning => pal.amber,
            DiagSeverity::Info => pal.accent,
        };
        egui::Frame::new()
            .fill(pal.card_bg)
            .stroke(Stroke::new(1.0, pal.border))
            .corner_radius(CornerRadius::same(6))
            .inner_margin(egui::Margin::same(8))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new(d.severity.as_str()).color(sev_color).strong());
                    ui.label(RichText::new(&d.rule_id).monospace().small());
                    ui.label(RichText::new(&d.harness).color(pal.muted).small());
                });
                ui.label(&d.message);
                ui.label(RichText::new(format!("Fix: {}", d.suggested_fix)).color(pal.green).small());
                ui.horizontal(|ui| {
                    ui.label(RichText::new(&d.path).monospace().small().color(pal.muted));
                    if ui.small_button("Copy Path").clicked() {
                        ui.ctx().copy_text(d.path.clone());
                    }
                });
            });
        ui.add_space(4.0);
    }
}

fn render_drift(
    ui: &mut egui::Ui,
    bundle: Option<&AiAuditBundle>,
    q: &str,
    pal: Palette,
) -> Option<(String, String)> {
    let Some(bundle) = bundle else {
        ui.label(RichText::new("Run a scan first to view Multi-Harness & Drift analysis.").color(pal.muted));
        return None;
    };
    if bundle.multi_harness.groups.is_empty() {
        ui.label(RichText::new("No multi-harness overlaps or drift detected.").color(pal.green));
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
            OverlapKind::DriftedMultiHarness => pal.rose,
            OverlapKind::PrecedenceShadow => pal.amber,
            OverlapKind::MirroredMultiHarness => pal.accent,
            OverlapKind::MultiProjectCopy => pal.purple,
            OverlapKind::SymlinkedMultiHarness => pal.green,
        };
        egui::Frame::new()
            .fill(pal.card_bg)
            .stroke(Stroke::new(1.0, pal.border))
            .corner_radius(CornerRadius::same(6))
            .inner_margin(egui::Margin::same(10))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new(&g.canonical_name).strong());
                    ui.label(RichText::new(g.overlap_kind.as_str()).color(badge_color).small());
                    ui.label(RichText::new(g.harnesses.join(", ")).color(pal.muted).small());
                });
                ui.label(&g.recommendation);
                for p in &g.paths {
                    ui.label(RichText::new(p).monospace().small().color(pal.muted));
                }
                if g.overlap_kind == OverlapKind::DriftedMultiHarness && g.paths.len() >= 2 {
                    if ui.small_button("Sync Newest -> Oldest").clicked() {
                        sync_req = Some((g.paths[0].clone(), g.paths[g.paths.len() - 1].clone()));
                    }
                    if !g.diff_lines.is_empty() {
                        ui.push_id((&g.canonical_name, &g.kind), |ui| {
                            ui.collapsing("Show git diff", |ui| {
                                for dl in &g.diff_lines {
                                    let color = match dl.tag.as_str() {
                                        "+" => pal.green,
                                        "-" => pal.rose,
                                        _ => pal.muted,
                                    };
                                    ui.label(
                                        RichText::new(format!("{}{}", dl.tag, dl.text.trim_end_matches('\n')))
                                            .monospace()
                                            .small()
                                            .color(color),
                                    );
                                }
                            });
                        });
                    }
                }
            });
        ui.add_space(6.0);
    }
    sync_req
}

fn render_hardware(ui: &mut egui::Ui, hw: Option<&HardwareReport>, pal: Palette) {
    let Some(hw) = hw else {
        ui.label(
            RichText::new("Click 'Run Hardware Profile & Benchmark' to measure CPU, RAM, GPU/VRAM, live local runtimes, and LLM parameter capacity.")
                .color(pal.muted),
        );
        return;
    };

    egui::Frame::new()
        .fill(pal.card_bg)
        .stroke(Stroke::new(1.0, pal.border))
        .corner_radius(CornerRadius::same(6))
        .inner_margin(egui::Margin::same(10))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.label(RichText::new(format!("{} ({}) - {}", hw.os, hw.arch, hw.cpu_brand)).strong());
            ui.label(
                RichText::new(format!(
                    "Threads: {} | RAM: {:.1} / {:.1} GB available",
                    hw.logical_cores, hw.ram_available_gb, hw.ram_total_gb
                ))
                .color(pal.muted),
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
                .color(pal.accent),
            );
            for g in &hw.gpus {
                let vram = g
                    .vram_total_mb
                    .map(|mb| format!("{:.1} GB", mb as f64 / 1024.0))
                    .unwrap_or_else(|| "Unknown".to_string());
                ui.label(
                    RichText::new(format!("GPU: {} | VRAM: {} ({})", g.name, vram, g.source))
                        .color(pal.green),
                );
            }
        });

    ui.add_space(8.0);
    ui.label(RichText::new("Live Local LLM Runtimes").strong());
    ui.horizontal_wrapped(|ui| {
        for r in &hw.live_runtimes {
            let color = if r.running { pal.green } else { pal.muted };
            let status = if r.running { "ON" } else { "OFF" };
            ui.label(RichText::new(format!("[{}] {}:{}", status, r.name, r.port)).color(color).small());
        }
    });

    ui.add_space(8.0);
    ui.label(RichText::new("Estimated Local Model Capacity (@ 8k context, Q4_K_M / Q6_K / Q8_0)").strong());
    for c in &hw.capacity_matrix {
        let color = match c.fit.as_str() {
            "GPU Full" => pal.green,
            "Hybrid GPU+RAM" => pal.accent,
            "CPU/RAM Only" => pal.amber,
            _ => pal.rose,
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

fn kpi_card(ui: &mut egui::Ui, label: &str, value: &str, accent: Color32, pal: Palette) {
    egui::Frame::new()
        .fill(pal.card_bg)
        .stroke(Stroke::new(1.0, pal.border))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(egui::Margin::symmetric(14, 10))
        .show(ui, |ui| {
            ui.vertical(|ui| {
                ui.set_min_width(115.0);
                ui.label(RichText::new(label).small().color(pal.muted));
                ui.add_space(2.0);
                ui.label(RichText::new(value).strong().size(20.0).color(accent));
            });
        });
}
