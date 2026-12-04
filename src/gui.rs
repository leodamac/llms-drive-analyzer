//! Native Windows desktop GUI built with eframe / egui.

use crate::analyzer::{
    build_snapshot_and_index_with_progress, fmt_bytes, load_folder_index, load_snapshot,
    save_snapshot_and_index, seed_default_proposals,
};
use crate::cleaner::{
    execute_proposals_bg, reveal_in_explorer, validate_path_safe, CleanProgressState,
    SharedCleanProgress,
};
use crate::llm::{request_proposals, LlmRequest};
use crate::logger;
use crate::model::{CleanupProposal, FolderEntry, FolderIndex, ScanProgress, ScanSnapshot};
use crate::platform::format_unix_ts;
use crate::proposals::{
    add_proposal, delete_proposal, generate_cleanup_script, load_proposals,
    merge_heuristic_proposals, update_status,
};
use crate::scanner::scan_roots_with_progress;
use crate::server::search_index_and_snapshot;
use crate::updater::{self, ReleaseInfo, UpdateCheckOutcome, UpdateInstallState};
use anyhow::Result;
use eframe::egui::{self, Color32, CornerRadius, RichText, Stroke};
use parking_lot::Mutex;
use std::path::PathBuf;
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tab {
    Proposals,
    Overview,
    Explorer,
    Duplicates,
    Caches,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LlmProvider {
    Ollama,
    OpenAiCompat,
    Gemini,
}

struct LlmJobState {
    running: bool,
    result_msg: Option<String>,
    error_msg: Option<String>,
    finished: bool,
}

struct ConfirmCleanupModal {
    proposals: Vec<CleanupProposal>,
    permanent: bool,
    confirmed: bool,
}

#[derive(Default)]
struct UpdateCheckJobState {
    running: bool,
    finished: bool,
    manual: bool,
    result: Option<std::result::Result<UpdateCheckOutcome, String>>,
}

type ScanReadyResult = Arc<Mutex<Option<(ScanSnapshot, FolderIndex, Vec<CleanupProposal>)>>>;

fn load_app_icon() -> Option<egui::IconData> {
    eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon.png")).ok()
}

pub fn run_native_gui(data_dir: PathBuf) -> Result<()> {
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("Drive Analyzer")
        .with_decorations(false)
        .with_resizable(true)
        .with_inner_size([1380.0, 860.0])
        .with_min_inner_size([960.0, 620.0]);
    if let Some(icon) = load_app_icon() {
        viewport = viewport.with_icon(icon);
    }

    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };

    eframe::run_native(
        "Drive Analyzer",
        options,
        Box::new(move |cc| {
            let mut visuals = egui::Visuals::dark();
            visuals.panel_fill = Color32::from_rgb(13, 17, 23);
            visuals.window_fill = Color32::from_rgb(20, 25, 35);
            visuals.extreme_bg_color = Color32::from_rgb(9, 12, 17);
            visuals.widgets.inactive.corner_radius = CornerRadius::same(6);
            visuals.widgets.hovered.corner_radius = CornerRadius::same(6);
            visuals.widgets.active.corner_radius = CornerRadius::same(6);
            cc.egui_ctx.set_visuals(visuals);

            let mut style = (*cc.egui_ctx.style()).clone();
            style.spacing.button_padding = egui::vec2(12.0, 6.0);
            style.spacing.item_spacing = egui::vec2(8.0, 8.0);
            cc.egui_ctx.set_style(style);

            Ok(Box::new(DriveAnalyzerApp::new(&cc.egui_ctx, data_dir)))
        }),
    )
    .map_err(|e| anyhow::anyhow!("eframe error: {}", e))
}

struct DriveAnalyzerApp {
    data_dir: PathBuf,
    snapshot: Option<ScanSnapshot>,
    folder_index: Option<FolderIndex>,
    proposals: Vec<CleanupProposal>,

    tab: Tab,
    filter: String,
    hide_skipped: bool,
    hide_executed: bool,
    banner: Option<(String, bool)>, // (msg, is_error)

    // Explorer state
    browse_path: String,
    search_query: String,
    search_folders: Vec<(String, u64, u64)>,
    search_files: Vec<(String, u64)>,
    search_active: bool,

    // Scan background state
    scan_progress: Arc<ScanProgress>,
    scan_result_ready: ScanReadyResult,
    was_scanning: bool,

    // Cleaner background state
    clean_progress: SharedCleanProgress,
    was_cleaning: bool,
    show_clean_summary: bool,

    // Modals
    confirm_modal: Option<ConfirmCleanupModal>,
    script_modal: Option<String>,
    llm_open: bool,
    llm_provider: LlmProvider,
    llm_endpoint: String,
    llm_model: String,
    llm_api_key: String,
    llm_goal: String,
    llm_job: Arc<Mutex<LlmJobState>>,

    // Auto-updater state
    update_check_job: Arc<Mutex<UpdateCheckJobState>>,
    available_update: Option<ReleaseInfo>,
    update_modal_open: bool,
    update_install_state: Arc<Mutex<UpdateInstallState>>,

    // Brand texture
    brand_icon: Option<egui::TextureHandle>,
}

impl DriveAnalyzerApp {
    fn new(ctx: &egui::Context, data_dir: PathBuf) -> Self {
        updater::cleanup_stale_backup_exe();
        let snapshot = load_snapshot(&data_dir);
        let folder_index = load_folder_index(&data_dir);
        let proposals = load_proposals(&data_dir);
        let brand_icon = load_app_icon().map(|icon| {
            let img = egui::ColorImage::from_rgba_unmultiplied(
                [icon.width as usize, icon.height as usize],
                &icon.rgba,
            );
            ctx.load_texture("brand_icon", img, egui::TextureOptions::LINEAR)
        });

        let mut app = Self {
            data_dir,
            snapshot,
            folder_index,
            proposals,
            tab: Tab::Proposals,
            filter: String::new(),
            hide_skipped: false,
            hide_executed: false,
            banner: None,
            browse_path: String::new(),
            search_query: String::new(),
            search_folders: Vec::new(),
            search_files: Vec::new(),
            search_active: false,
            scan_progress: Arc::new(ScanProgress::new()),
            scan_result_ready: Arc::new(Mutex::new(None)),
            was_scanning: false,
            clean_progress: Arc::new(Mutex::new(CleanProgressState::default())),
            was_cleaning: false,
            show_clean_summary: false,
            confirm_modal: None,
            script_modal: None,
            llm_open: false,
            llm_provider: LlmProvider::Ollama,
            llm_endpoint: "http://localhost:11434/v1/chat/completions".to_string(),
            llm_model: "qwen2.5:14b".to_string(),
            llm_api_key: String::new(),
            llm_goal: "Reclaim maximum space safely on C: and D:, consolidate duplicate game/recomp assets, and keep active projects intact.".to_string(),
            llm_job: Arc::new(Mutex::new(LlmJobState {
                running: false,
                result_msg: None,
                error_msg: None,
                finished: false,
            })),
            update_check_job: Arc::new(Mutex::new(UpdateCheckJobState::default())),
            available_update: None,
            update_modal_open: false,
            update_install_state: Arc::new(Mutex::new(UpdateInstallState::default())),
            brand_icon,
        };
        app.start_update_check(false);
        app
    }

    fn reload_from_disk(&mut self) {
        self.snapshot = load_snapshot(&self.data_dir);
        self.folder_index = load_folder_index(&self.data_dir);
        self.proposals = load_proposals(&self.data_dir);
    }

    fn start_scan(&mut self, roots: Vec<String>) {
        if !self.scan_progress.try_start(roots.len(), 0) {
            return;
        }
        logger::info(&format!("Starting drive scan for roots: {:?}", roots));
        self.banner = None;
        self.was_scanning = true;
        let data_dir = self.data_dir.clone();
        let prog = Arc::clone(&self.scan_progress);
        let ready = Arc::clone(&self.scan_result_ready);

        std::thread::spawn(move || {
            let scan_out = scan_roots_with_progress(&roots, 8, Some(&prog));
            let (snap, idx) =
                build_snapshot_and_index_with_progress(&scan_out, 1024 * 1024, 6, Some(&prog));
            prog.set_phase("saving", "Saving snapshot, folder index, and proposals...");
            let heur = seed_default_proposals(&snap);
            match save_snapshot_and_index(&data_dir, &snap, &idx)
                .and_then(|_| merge_heuristic_proposals(&data_dir, heur))
            {
                Ok(merged) => {
                    *ready.lock() = Some((snap, idx, merged));
                    prog.finish_ok("Scan complete");
                }
                Err(e) => {
                    prog.finish_err(&e.to_string());
                }
            }
        });
    }

    fn start_llm_job(&mut self) {
        let Some(snap) = self.snapshot.clone() else {
            self.banner = Some(("Run a drive scan first before querying an LLM.".to_string(), true));
            return;
        };
        {
            let mut st = self.llm_job.lock();
            if st.running {
                return;
            }
            st.running = true;
            st.finished = false;
            st.result_msg = None;
            st.error_msg = None;
        }
        let provider_str = match self.llm_provider {
            LlmProvider::Ollama => "ollama",
            LlmProvider::OpenAiCompat => "openai_compat",
            LlmProvider::Gemini => "gemini",
        }
        .to_string();
        let req = LlmRequest {
            provider: provider_str,
            endpoint: Some(self.llm_endpoint.clone()),
            api_key: if self.llm_api_key.trim().is_empty() {
                None
            } else {
                Some(self.llm_api_key.clone())
            },
            model: self.llm_model.clone(),
            goal: Some(self.llm_goal.clone()),
        };
        let data_dir = self.data_dir.clone();
        let job = Arc::clone(&self.llm_job);

        std::thread::spawn(move || {
            let res = request_proposals(&data_dir, &snap, &req);
            let mut st = job.lock();
            st.running = false;
            st.finished = true;
            match res {
                Ok(r) => {
                    st.result_msg = Some(format!("Added {} LLM proposal(s).", r.proposals.len()));
                }
                Err(e) => {
                    st.error_msg = Some(e.to_string());
                }
            }
        });
    }

    fn run_explorer_search(&mut self) {
        let q = self.search_query.trim().to_ascii_lowercase();
        if q.is_empty() {
            self.search_active = false;
            return;
        }
        let val = search_index_and_snapshot(
            self.folder_index.as_ref(),
            self.snapshot.as_ref(),
            &q,
            60,
        );
        self.search_folders = val["folders"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .filter_map(|x| {
                        Some((
                            x["path"].as_str()?.to_string(),
                            x["bytes"].as_u64()?,
                            x["files"].as_u64()?,
                        ))
                    })
                    .collect()
            })
            .unwrap_or_default();
        self.search_files = val["files"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .filter_map(|x| Some((x["path"].as_str()?.to_string(), x["size"].as_u64()?)))
                    .collect()
            })
            .unwrap_or_default();
        self.search_active = true;
    }

    fn poll_background_tasks(&mut self, ctx: &egui::Context) {
        let scan_st = self.scan_progress.snapshot();
        if scan_st.running {
            ctx.request_repaint_after(Duration::from_millis(120));
        } else if self.was_scanning {
            self.was_scanning = false;
            if let Some((snap, idx, props)) = self.scan_result_ready.lock().take() {
                logger::info(&format!(
                    "Drive scan completed ({} proposals loaded)",
                    props.len()
                ));
                self.snapshot = Some(snap);
                self.folder_index = Some(idx);
                self.proposals = props;
                self.banner = Some(("Drive scan complete!".to_string(), false));
            } else if let Some(err) = scan_st.last_error {
                logger::error(&format!("Drive scan failed: {}", err));
                self.banner = Some((format!("Scan failed: {}", err), true));
            }
        }

        let clean_running = { self.clean_progress.lock().running };
        if clean_running {
            ctx.request_repaint_after(Duration::from_millis(120));
        } else if self.was_cleaning {
            self.was_cleaning = false;
            self.show_clean_summary = true;
            self.proposals = load_proposals(&self.data_dir);
        }

        let llm_done = {
            let mut st = self.llm_job.lock();
            if st.running {
                ctx.request_repaint_after(Duration::from_millis(150));
                None
            } else if st.finished {
                st.finished = false;
                Some((st.result_msg.take(), st.error_msg.take()))
            } else {
                None
            }
        };
        if let Some((ok_msg, err_msg)) = llm_done {
            if let Some(m) = ok_msg {
                logger::info(&format!("AI assistant completed: {}", m));
                self.proposals = load_proposals(&self.data_dir);
                self.banner = Some((m, false));
                self.llm_open = false;
            } else if let Some(e) = err_msg {
                logger::error(&format!("AI assistant failed: {}", e));
                self.banner = Some((format!("LLM error: {}", e), true));
            }
        }

        let update_done = {
            let mut st = self.update_check_job.lock();
            if st.running {
                ctx.request_repaint_after(Duration::from_millis(150));
                None
            } else if st.finished {
                st.finished = false;
                Some((st.manual, st.result.take()))
            } else {
                None
            }
        };
        if let Some((manual, Some(res))) = update_done {
            match res {
                Ok(UpdateCheckOutcome::UpdateAvailable(info)) => {
                    logger::info(&format!(
                        "Update available: v{} -> v{}",
                        updater::CURRENT_VERSION,
                        info.version
                    ));
                    self.available_update = Some(info.clone());
                    let prefs = updater::load_update_prefs(&self.data_dir);
                    if manual || prefs.skipped_version.as_deref() != Some(info.version.as_str()) {
                        self.update_modal_open = true;
                    }
                }
                Ok(UpdateCheckOutcome::UpToDate { latest_version }) => {
                    logger::info(&format!(
                        "Update check complete: up to date (v{}, latest v{})",
                        updater::CURRENT_VERSION,
                        latest_version
                    ));
                    self.available_update = None;
                    if manual {
                        self.banner = Some((
                            format!(
                                "You're up to date (v{}, latest on GitHub: v{}).",
                                updater::CURRENT_VERSION,
                                latest_version
                            ),
                            false,
                        ));
                    }
                }
                Err(err) => {
                    logger::warn(&format!("Update check failed: {}", err));
                    if manual {
                        self.banner = Some((format!("Update check failed: {}", err), true));
                    }
                }
            }
        }

        let (install_running, ready_to_exit) = {
            let st = self.update_install_state.lock();
            (st.running, st.ready_to_exit)
        };
        if install_running {
            ctx.request_repaint_after(Duration::from_millis(120));
        }
        if ready_to_exit {
            logger::info("Update staged; closing window to complete self-replace and restart.");
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }

    fn start_update_check(&mut self, manual: bool) {
        {
            let mut st = self.update_check_job.lock();
            if st.running {
                return;
            }
            st.running = true;
            st.finished = false;
            st.manual = manual;
            st.result = None;
        }
        let job = Arc::clone(&self.update_check_job);
        std::thread::spawn(move || {
            let res = updater::check_for_update().map_err(|e| e.to_string());
            let mut st = job.lock();
            st.running = false;
            st.finished = true;
            st.result = Some(res);
        });
    }
}

impl eframe::App for DriveAnalyzerApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll_background_tasks(ctx);
        handle_frameless_window_chrome(ctx);

        let scan_st = self.scan_progress.snapshot();
        let is_maximized = ctx.input(|i| i.viewport().maximized.unwrap_or(false));

        // Unified Custom Title Bar + Toolbar
        let top_frame = egui::Frame::side_top_panel(&ctx.style())
            .fill(Color32::from_rgb(13, 17, 23))
            .inner_margin(egui::Margin::symmetric(16, 4));
        egui::TopBottomPanel::top("topbar")
            .frame(top_frame)
            .exact_height(42.0)
            .show(ctx, |ui| {
                let title_bar_rect = ui.max_rect();
                let title_bar_response = ui.interact(
                    title_bar_rect,
                    egui::Id::new("custom_title_bar_drag"),
                    egui::Sense::click_and_drag(),
                );
                if title_bar_response.double_clicked() {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(!is_maximized));
                }
                if title_bar_response.drag_started_by(egui::PointerButton::Primary) {
                    ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
                }

                ui.horizontal_centered(|ui| {
                    if let Some(tex) = &self.brand_icon {
                        ui.add(egui::Image::new(tex).fit_to_exact_size(egui::vec2(20.0, 20.0)));
                    }
                    ui.label(
                        RichText::new("Drive Analyzer")
                            .size(14.5)
                            .strong()
                            .color(Color32::WHITE),
                    );
                    ui.label(
                        RichText::new(format!("v{}", updater::CURRENT_VERSION))
                            .small()
                            .color(MUTED),
                    );
                    if let Some(rel) = self.available_update.clone() {
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new(format!("Update v{}", rel.version))
                                        .strong()
                                        .color(Color32::from_rgb(8, 18, 38)),
                                )
                                .fill(GREEN),
                            )
                            .on_hover_text("A newer release is available on GitHub")
                            .clicked()
                        {
                            self.update_modal_open = true;
                        }
                    }
                    if let Some(s) = &self.snapshot {
                        ui.label(
                            RichText::new(format!(
                                "· Last scan {}",
                                s.generated_at.replace('T', " ").trim_end_matches('Z')
                            ))
                            .color(MUTED)
                            .small(),
                        );
                    }

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if window_control_button(ui, WindowControlKind::Close, is_maximized)
                            .on_hover_text("Close")
                            .clicked()
                        {
                            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                        }
                        if window_control_button(
                            ui,
                            WindowControlKind::MaximizeRestore,
                            is_maximized,
                        )
                        .on_hover_text(if is_maximized { "Restore" } else { "Maximize" })
                        .clicked()
                        {
                            ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(!is_maximized));
                        }
                        if window_control_button(ui, WindowControlKind::Minimize, is_maximized)
                            .on_hover_text("Minimize")
                            .clicked()
                        {
                            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
                        }

                        ui.separator();

                        let scan_label = if scan_st.running {
                            "Scanning…"
                        } else {
                            "Scan Drives"
                        };
                        let scan_btn = egui::Button::new(
                            RichText::new(scan_label)
                                .strong()
                                .color(Color32::from_rgb(8, 18, 38)),
                        )
                        .fill(ACCENT);
                        if ui
                            .add_enabled(!scan_st.running, scan_btn)
                            .on_hover_text("Scan C:\\ and D:\\ read-only to analyze space and duplicates")
                            .clicked()
                        {
                            self.start_scan(vec![r"C:\".to_string(), r"D:\".to_string()]);
                        }

                        if ui
                            .button("AI Assistant")
                            .on_hover_text("Analyze scan results and propose cleanups with AI")
                            .clicked()
                        {
                            self.llm_open = !self.llm_open;
                        }

                        let checking = self.update_check_job.lock().running;
                        ui.menu_button("More", |ui| {
                            let upd_label = if checking {
                                "Checking for Updates…"
                            } else {
                                "Check for Updates"
                            };
                            if ui.add_enabled(!checking, egui::Button::new(upd_label)).clicked() {
                                self.start_update_check(true);
                                ui.close_menu();
                            }
                            if ui.button("Reload from Disk").clicked() {
                                self.reload_from_disk();
                                self.banner = Some(("Reloaded data from disk.".to_string(), false));
                                ui.close_menu();
                            }
                            if ui.button("Open Log File").clicked() {
                                if let Some(log_path) = logger::log_file_path() {
                                    reveal_in_explorer(&log_path.to_string_lossy());
                                } else {
                                    self.banner =
                                        Some(("Log file is not initialized yet.".to_string(), true));
                                }
                                ui.close_menu();
                            }
                        });

                        if self.snapshot.is_some() {
                            ui.add(
                                egui::TextEdit::singleline(&mut self.filter)
                                    .desired_width(200.0)
                                    .hint_text("Filter current view..."),
                            );
                        }
                    });
                });
            });

        // Main Body
        let central_frame = egui::Frame::central_panel(&ctx.style())
            .fill(Color32::from_rgb(13, 17, 23))
            .inner_margin(egui::Margin::symmetric(16, 14));
        egui::CentralPanel::default().frame(central_frame).show(ctx, |ui| {
            // Live Scan Progress Panel
            let show_scan_panel = scan_st.running || scan_st.phase == "error";
            if show_scan_panel {
                render_scan_progress_panel(ui, &scan_st);
                ui.add_space(8.0);
            }

            // Live / Finished Cleanup Execution Panel
            let clean_st = self.clean_progress.lock().clone();
            if clean_st.running || (self.show_clean_summary && clean_st.finished) {
                let mut dismiss_clicked = false;
                let mut rescan_clicked = false;
                render_clean_progress_panel(
                    ui,
                    &clean_st,
                    &mut dismiss_clicked,
                    &mut rescan_clicked,
                );
                if dismiss_clicked {
                    self.show_clean_summary = false;
                }
                if rescan_clicked {
                    self.show_clean_summary = false;
                    self.start_scan(vec![r"C:\".to_string(), r"D:\".to_string()]);
                }
                ui.add_space(8.0);
            }

            // Status Banner
            if let Some((msg, is_err)) = &self.banner.clone() {
                let border_c = if *is_err { ROSE } else { ACCENT };
                card_frame(border_c).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(msg).color(if *is_err { ROSE } else { Color32::WHITE }));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.small_button("×").clicked() {
                                self.banner = None;
                            }
                        });
                    });
                });
                ui.add_space(6.0);
            }

            if self.snapshot.is_none() {
                if !show_scan_panel {
                    self.render_empty_hero(ui);
                }
            } else {
                // KPI Cards
                self.render_kpis(ui);
                ui.add_space(14.0);

                // Tabs
                egui::Frame::default()
                    .fill(CARD_BG)
                    .stroke(Stroke::new(1.0_f32, BORDER))
                    .corner_radius(CornerRadius::same(8))
                    .inner_margin(egui::Margin::same(4))
                    .show(ui, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing.x = 4.0;
                            for (t, label) in [
                                (Tab::Proposals, "Cleanup Plan"),
                                (Tab::Overview, "Overview"),
                                (Tab::Explorer, "Folder Explorer"),
                                (Tab::Duplicates, "Duplicates"),
                                (Tab::Caches, "Caches & Temp"),
                            ] {
                                let selected = self.tab == t;
                                let text = if selected {
                                    RichText::new(label).color(Color32::from_rgb(8, 18, 38)).strong()
                                } else {
                                    RichText::new(label).color(MUTED)
                                };
                                let btn = egui::Button::new(text)
                                    .fill(if selected { ACCENT } else { Color32::TRANSPARENT })
                                    .stroke(Stroke::NONE)
                                    .corner_radius(CornerRadius::same(6));
                                if ui.add(btn).clicked() {
                                    self.tab = t;
                                }
                            }
                        });
                    });
                ui.add_space(14.0);

                // Tab Content
                egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                    match self.tab {
                        Tab::Proposals => self.render_proposals_tab(ui),
                        Tab::Overview => self.render_overview_tab(ui),
                        Tab::Explorer => self.render_explorer_tab(ui),
                        Tab::Duplicates => self.render_duplicates_tab(ui),
                        Tab::Caches => self.render_caches_tab(ui),
                    }
                });
            }
        });

        // Modals
        self.render_confirm_modal(ctx);
        self.render_script_modal(ctx);
        self.render_llm_modal(ctx);
        self.render_update_modal(ctx);
    }
}

impl DriveAnalyzerApp {
    fn render_empty_hero(&mut self, ui: &mut egui::Ui) {
        let mut trigger_scan = false;
        ui.add_space(28.0);
        ui.vertical_centered(|ui| {
            ui.set_max_width(640.0);
            card_frame(BORDER).show(ui, |ui| {
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    if let Some(tex) = &self.brand_icon {
                        ui.add(egui::Image::new(tex).fit_to_exact_size(egui::vec2(48.0, 48.0)));
                        ui.add_space(10.0);
                    }
                    ui.vertical(|ui| {
                        ui.label(
                            RichText::new("Analyze & Reclaim Disk Space")
                                .size(18.0)
                                .strong()
                                .color(Color32::WHITE),
                        );
                        ui.add_space(2.0);
                        ui.add(
                            egui::Label::new(
                                RichText::new(
                                    "Run a fast, read-only scan across your drives to find safe caches, oversized folders, and exact duplicate files. Nothing is deleted without your explicit confirmation.",
                                )
                                .color(MUTED),
                            )
                            .wrap(),
                        );
                        ui.add_space(10.0);
                        let cta = egui::Button::new(
                            RichText::new("Start Drive Scan (C:\\ & D:\\)")
                                .strong()
                                .color(Color32::from_rgb(8, 18, 38)),
                        )
                        .fill(ACCENT);
                        if ui.add(cta).clicked() {
                            trigger_scan = true;
                        }
                    });
                });
                ui.add_space(10.0);
            });
        });
        if trigger_scan {
            self.start_scan(vec![r"C:\".to_string(), r"D:\".to_string()]);
        }
    }

    fn render_kpis(&self, ui: &mut egui::Ui) {
        let Some(s) = &self.snapshot else {
            return;
        };
        let total_used: u64 = s.drives.iter().map(|d| d.used_bytes).sum();
        let total_free: u64 = s.drives.iter().map(|d| d.free_bytes).sum();
        let total_dups = s
            .summary
            .cross_drive_user_dup_bytes
            .saturating_add(s.summary.same_drive_user_dup_bytes);
        let queued: Vec<&CleanupProposal> = self.proposals.iter().filter(|p| p.status == "approved").collect();
        let queued_bytes: u64 = queued.iter().map(|p| p.estimated_bytes).sum();

        let cards = [
            (
                "STORAGE USED",
                fmt_bytes(total_used),
                format!("{} free across {} drives", fmt_bytes(total_free), s.drives.len()),
                Color32::WHITE,
            ),
            (
                "SAFE TO CLEAN",
                fmt_bytes(s.summary.safe_reclaimable_bytes),
                "DriveFS, GPU caches, Temp, Recycle Bin".to_string(),
                GREEN,
            ),
            (
                "DUPLICATES",
                fmt_bytes(total_dups),
                format!(
                    "{} cross-drive · {} same-drive",
                    fmt_bytes(s.summary.cross_drive_user_dup_bytes),
                    fmt_bytes(s.summary.same_drive_user_dup_bytes)
                ),
                ACCENT,
            ),
            (
                "QUEUED",
                fmt_bytes(queued_bytes),
                format!("{} queued of {} proposals", queued.len(), self.proposals.len()),
                AMBER,
            ),
        ];

        ui.columns(4, |cols| {
            for (i, (lbl, val, sub, color)) in cards.iter().enumerate() {
                card_frame(BORDER).show(&mut cols[i], |ui| {
                    ui.set_min_height(60.0);
                    ui.label(RichText::new(*lbl).small().color(MUTED));
                    ui.label(RichText::new(val).size(20.0).strong().color(*color));
                    ui.label(RichText::new(sub).small().color(MUTED));
                });
            }
        });
    }

    fn render_proposals_tab(&mut self, ui: &mut egui::Ui) {
        let q = self.filter.to_ascii_lowercase();
        let queued: Vec<CleanupProposal> = self
            .proposals
            .iter()
            .filter(|p| p.status == "approved")
            .cloned()
            .collect();
        let queued_bytes: u64 = queued.iter().map(|p| p.estimated_bytes).sum();
        let clean_running = { self.clean_progress.lock().running };

        card_frame(BORDER).show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new(format!("Cleanup Plan ({})", self.proposals.len()))
                        .size(15.0)
                        .strong(),
                );
                ui.checkbox(&mut self.hide_skipped, "Hide Skipped");
                ui.checkbox(&mut self.hide_executed, "Hide Cleaned");

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let clean_label = format!("Clean Queued ({} · {})", queued.len(), fmt_bytes(queued_bytes));
                    let clean_btn = egui::Button::new(
                        RichText::new(clean_label)
                            .strong()
                            .color(Color32::from_rgb(8, 18, 38)),
                    )
                    .fill(GREEN);
                    if ui
                        .add_enabled(!queued.is_empty() && !clean_running, clean_btn)
                        .on_hover_text("Opens confirmation dialog to move queued items to Windows Recycle Bin")
                        .clicked()
                    {
                        self.confirm_modal = Some(ConfirmCleanupModal {
                            proposals: queued.clone(),
                            permanent: false,
                            confirmed: false,
                        });
                    }

                    if ui.button("Preview Script").clicked() {
                        self.script_modal = Some(generate_cleanup_script(&self.proposals, true));
                    }
                });
            });
        });
        ui.add_space(12.0);

        let mut actions: Vec<(String, &'static str)> = Vec::new();
        let mut clean_single: Option<CleanupProposal> = None;
        let mut discard_id: Option<String> = None;

        for p in &self.proposals {
            if self.hide_skipped && p.status == "dismissed" {
                continue;
            }
            if self.hide_executed && p.status == "executed" {
                continue;
            }
            if !q.is_empty() {
                let hay = format!("{} {} {} {}", p.title, p.rationale, p.source, p.paths.join(" "))
                    .to_ascii_lowercase();
                if !hay.contains(&q) {
                    continue;
                }
            }

            let border_c = match p.status.as_str() {
                "approved" => GREEN,
                "executed" => ACCENT,
                _ => BORDER,
            };

            ui.push_id(&p.id, |ui| {
                egui::Frame::default()
                    .fill(CARD_BG_2)
                    .stroke(Stroke::new(1.0_f32, border_c))
                    .corner_radius(CornerRadius::same(10))
                    .inner_margin(egui::Margin::symmetric(16, 14))
                    .show(ui, |ui| {
                        // Row 1: Header (1 tier chip, optional non-pending status chip, title, size)
                        ui.horizontal(|ui| {
                            let tier_c = match p.tier.as_str() {
                                "safe" => GREEN,
                                "caution" => ROSE,
                                _ => AMBER,
                            };
                            pill(ui, &p.tier.to_ascii_uppercase(), tier_c);
                            match p.status.as_str() {
                                "approved" => pill(ui, "QUEUED", GREEN),
                                "dismissed" => pill(ui, "SKIPPED", MUTED),
                                "executed" => pill(ui, "CLEANED", ACCENT),
                                _ => {}
                            }
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                ui.label(
                                    RichText::new(fmt_bytes(p.estimated_bytes))
                                        .strong()
                                        .color(Color32::WHITE),
                                );
                                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                                    let display_title = display_proposal_title(&p.title, p.estimated_bytes);
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(display_title).strong().color(Color32::WHITE),
                                        )
                                        .wrap(),
                                    );
                                });
                            });
                        });

                        ui.add_space(6.0);
                        // Row 2: Wrapped rationale
                        ui.add(egui::Label::new(RichText::new(&p.rationale).color(MUTED)).wrap());

                        // Row 3: Keep path & expandable Target paths
                        if let Some(keep) = &p.keep_path {
                            ui.add_space(8.0);
                            ui.horizontal_wrapped(|ui| {
                                ui.label(RichText::new(format!("KEEP: {}", keep)).monospace().small().color(GREEN));
                                if ui.small_button("Open").clicked() {
                                    reveal_in_explorer(keep);
                                }
                            });
                        }

                        if !p.paths.is_empty() {
                            ui.add_space(if p.keep_path.is_some() { 6.0 } else { 8.0 });
                            egui::CollapsingHeader::new(format!("Target paths ({})", p.paths.len()))
                                .id_salt(("target_paths", &p.id))
                                .show(ui, |ui| {
                                    for path in &p.paths {
                                        ui.horizontal_wrapped(|ui| {
                                            ui.label(RichText::new(path).monospace().small().color(MUTED));
                                            if ui.small_button("Open").clicked() {
                                                reveal_in_explorer(path);
                                            }
                                        });
                                    }
                                });
                        }

                        ui.add_space(10.0);
                        // Row 4: Quiet Action Footer
                        ui.horizontal_wrapped(|ui| {
                            let is_queued = p.status == "approved";
                            let q_label = if is_queued { "Queued" } else { "Queue" };
                            let next_q = if is_queued { "pending" } else { "approved" };
                            let q_btn = egui::Button::new(RichText::new(q_label).color(GREEN))
                                .fill(Color32::from_rgba_unmultiplied(52, 211, 153, 28))
                                .stroke(Stroke::new(1.0_f32, GREEN));
                            if ui
                                .add(q_btn)
                                .on_hover_text("Include in the cleanup queue (does not delete files immediately)")
                                .clicked()
                            {
                                actions.push((p.id.clone(), next_q));
                            }

                            if ui
                                .add_enabled(!clean_running && !p.paths.is_empty(), egui::Button::new("Clean…"))
                                .on_hover_text("Open confirmation prompt to clean this proposal's paths now")
                                .clicked()
                            {
                                clean_single = Some(p.clone());
                            }

                            let skip_label = if p.status == "dismissed" { "Restore" } else { "Skip" };
                            let next_skip = if p.status == "dismissed" { "pending" } else { "dismissed" };
                            if ui
                                .button(skip_label)
                                .on_hover_text("Mark as skipped so future scans remember you want to keep these files")
                                .clicked()
                            {
                                actions.push((p.id.clone(), next_skip));
                            }

                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if ui
                                    .add(egui::Button::new(RichText::new("×").color(MUTED)).fill(Color32::TRANSPARENT))
                                    .on_hover_text("Remove card from list (keeps files on disk)")
                                    .clicked()
                                {
                                    discard_id = Some(p.id.clone());
                                }
                            });
                        });
                    });
            });
            ui.add_space(10.0);
        }

        let mut changed = false;
        for (id, st) in actions {
            let _ = update_status(&self.data_dir, &id, st);
            changed = true;
        }
        if let Some(id) = discard_id {
            let _ = delete_proposal(&self.data_dir, &id);
            changed = true;
        }
        if changed {
            self.proposals = load_proposals(&self.data_dir);
        }
        if let Some(prop) = clean_single {
            self.confirm_modal = Some(ConfirmCleanupModal {
                proposals: vec![prop],
                permanent: false,
                confirmed: false,
            });
        }
    }

    fn render_overview_tab(&self, ui: &mut egui::Ui) {
        let Some(s) = &self.snapshot else {
            return;
        };
        let q = self.filter.to_ascii_lowercase();

        for d in &s.drives {
            card_frame(BORDER).show(ui, |ui| {
                let frac = if d.total_bytes > 0 {
                    d.used_bytes as f32 / d.total_bytes as f32
                } else {
                    0.0
                };
                ui.horizontal(|ui| {
                    ui.label(RichText::new(&d.root).size(15.0).strong());
                    ui.label(
                        RichText::new(format!(
                            "{} used / {} ({:.1}%) · Free: {} · Scanned {} files ({}) in {:.2}s",
                            fmt_bytes(d.used_bytes),
                            fmt_bytes(d.total_bytes),
                            frac * 100.0,
                            fmt_bytes(d.free_bytes),
                            d.scanned_files,
                            fmt_bytes(d.scanned_bytes),
                            d.scan_seconds
                        ))
                        .color(MUTED),
                    );
                });
                ui.add(egui::ProgressBar::new(frac).show_percentage());
                ui.add_space(6.0);

                if let Some(cats) = s.categories_by_drive.get(&d.drive_label) {
                    let max_b = cats.first().map(|c| c.bytes).unwrap_or(1).max(1);
                    for c in cats {
                        ui.horizontal(|ui| {
                            ui.set_min_width(180.0);
                            ui.add_sized([180.0, 18.0], egui::Label::new(&c.category));
                            let cf = c.bytes as f32 / max_b as f32;
                            ui.add_sized([280.0, 10.0], egui::ProgressBar::new(cf));
                            ui.label(format!("{} ({} files)", fmt_bytes(c.bytes), c.files));
                        });
                    }
                }
            });
            ui.add_space(8.0);
        }

        card_frame(BORDER).show(ui, |ui| {
            ui.label(RichText::new("Largest Individual Files").size(15.0).strong());
            ui.add_space(4.0);
            let mut all_files = Vec::new();
            for (drv, list) in &s.top_files_by_drive {
                for fl in list {
                    if !q.is_empty() && !fl.path.to_ascii_lowercase().contains(&q) {
                        continue;
                    }
                    all_files.push((drv.clone(), fl.clone()));
                }
            }
            all_files.sort_by_key(|a| std::cmp::Reverse(a.1.size));
            for (drv, fl) in all_files.into_iter().take(40) {
                ui.horizontal(|ui| {
                    pill(ui, &drv, ACCENT);
                    ui.label(RichText::new(fmt_bytes(fl.size)).strong());
                    ui.label(RichText::new(&fl.path).monospace().small());
                    if ui.small_button("Open").clicked() {
                        reveal_in_explorer(&fl.path);
                    }
                });
            }
        });
    }

    fn render_explorer_tab(&mut self, ui: &mut egui::Ui) {
        let Some(idx) = self.folder_index.clone() else {
            ui.label(RichText::new("No folder index available. Run a scan first.").color(MUTED));
            return;
        };

        card_frame(BORDER).show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new("Folder Explorer").size(15.0).strong());
                ui.add(
                    egui::TextEdit::singleline(&mut self.search_query)
                        .desired_width(240.0)
                        .hint_text("Search folders & large files..."),
                );
                if ui.button("Search").clicked() {
                    self.run_explorer_search();
                }
                if self.search_active && ui.button("Clear Search").clicked() {
                    self.search_active = false;
                }
                if !self.browse_path.is_empty() {
                    if ui.button("Open in Explorer").clicked() {
                        reveal_in_explorer(&self.browse_path);
                    }
                    let bp = self.browse_path.clone();
                    if let Some(entry) = idx.nodes.get(&bp.to_ascii_lowercase()) {
                        let eb = entry.bytes;
                        if ui.button("Propose Cleanup…").clicked() {
                            let _ = add_proposal(
                                &self.data_dir,
                                format!("Clean folder {} ({})", bp, fmt_bytes(eb)),
                                "review".to_string(),
                                vec![bp],
                                None,
                                eb,
                                "Added manually from Folder Explorer.".to_string(),
                                None,
                                "user".to_string(),
                            );
                            self.proposals = load_proposals(&self.data_dir);
                            self.tab = Tab::Proposals;
                            self.banner = Some(("Added folder cleanup proposal.".to_string(), false));
                        }
                    }
                }
            });

            // Quick chips
            ui.horizontal_wrapped(|ui| {
                let mut chips = idx.roots.clone();
                if let Ok(profile) = std::env::var("USERPROFILE") {
                    let prof = profile.trim_end_matches('\\');
                    chips.push(format!(r"{}\AppData\Local", prof));
                    chips.push(format!(r"{}\Downloads", prof));
                }
                chips.extend([
                    r"D:\Downloads".to_string(),
                    r"D:\Documents".to_string(),
                    r"D:\Games".to_string(),
                    r"D:\Software".to_string(),
                ]);
                for c in chips {
                    if ui.small_button(&c).clicked() {
                        self.browse_path = c;
                        self.search_active = false;
                    }
                }
            });

            // Breadcrumbs
            ui.horizontal_wrapped(|ui| {
                if ui.small_button("Roots").clicked() {
                    self.browse_path.clear();
                    self.search_active = false;
                }
                if !self.browse_path.is_empty() {
                    let parts: Vec<String> = self
                        .browse_path
                        .trim_end_matches('\\')
                        .split('\\')
                        .filter(|s| !s.is_empty())
                        .map(String::from)
                        .collect();
                    let mut acc = String::new();
                    let mut clicked_path: Option<String> = None;
                    for (i, p) in parts.iter().enumerate() {
                        acc = if i == 0 {
                            format!("{}\\", p)
                        } else {
                            format!("{}\\{}", acc.trim_end_matches('\\'), p)
                        };
                        ui.label(">");
                        if ui.small_button(p).clicked() {
                            clicked_path = Some(acc.clone());
                        }
                    }
                    if let Some(cp) = clicked_path {
                        self.browse_path = cp;
                        self.search_active = false;
                    }
                }
            });
        });
        ui.add_space(8.0);

        if self.search_active {
            card_frame(BORDER).show(ui, |ui| {
                ui.label(RichText::new("Search Results").strong());
                for (fp, b, files) in &self.search_folders {
                    ui.horizontal(|ui| {
                        pill(ui, "FOLDER", ACCENT);
                        if ui.link(RichText::new(fp).monospace()).clicked() {
                            self.browse_path = fp.clone();
                            self.search_active = false;
                        }
                        ui.label(format!("{} ({} files)", fmt_bytes(*b), files));
                    });
                }
                for (fp, b) in &self.search_files {
                    ui.horizontal(|ui| {
                        pill(ui, "FILE", PURPLE);
                        ui.label(RichText::new(fp).monospace().small());
                        ui.label(fmt_bytes(*b));
                        if ui.small_button("Open").clicked() {
                            reveal_in_explorer(fp);
                        }
                    });
                }
            });
            return;
        }

        if self.browse_path.is_empty() {
            card_frame(BORDER).show(ui, |ui| {
                ui.label(RichText::new("Drive Roots").strong());
                for r in &idx.roots {
                    if let Some(node) = idx.nodes.get(&r.to_ascii_lowercase()) {
                        ui.horizontal(|ui| {
                            draw_folder_icon(ui);
                            if ui.link(RichText::new(&node.path).size(14.0)).clicked() {
                                self.browse_path = node.path.clone();
                            }
                            ui.label(format!("{} · {} files", fmt_bytes(node.bytes), node.files));
                        });
                    }
                }
            });
            return;
        }

        let norm_key = {
            let mut n = self.browse_path.replace('/', "\\");
            if n.len() == 2 && n.as_bytes()[1] == b':' {
                n.push('\\');
            } else if n.len() > 3 {
                n = n.trim_end_matches('\\').to_string();
            }
            n.to_ascii_lowercase()
        };

        let Some(entry): Option<&FolderEntry> = idx.nodes.get(&norm_key) else {
            card_frame(BORDER).show(ui, |ui| {
                ui.label(RichText::new("Folder is smaller than 5 MB index threshold or was skipped.").color(MUTED));
            });
            return;
        };

        card_frame(BORDER).show(ui, |ui| {
            ui.label(
                RichText::new(format!(
                    "{} — {} across {} files",
                    entry.path,
                    fmt_bytes(entry.bytes),
                    entry.files
                ))
                .strong(),
            );
            ui.add_space(6.0);
            let max_sub = entry.subdirs.first().map(|s| s.bytes).unwrap_or(1).max(1);
            for sub in &entry.subdirs {
                ui.horizontal(|ui| {
                    draw_folder_icon(ui);
                    if ui.link(RichText::new(&sub.name).monospace()).clicked() {
                        self.browse_path = sub.path.clone();
                    }
                    let f = sub.bytes as f32 / max_sub as f32;
                    ui.add_sized([180.0, 8.0], egui::ProgressBar::new(f));
                    ui.label(format!("{} ({} files)", fmt_bytes(sub.bytes), sub.files));
                });
            }

            if !entry.top_files.is_empty() {
                ui.add_space(10.0);
                ui.label(RichText::new("Largest Direct Files").strong());
                for fl in &entry.top_files {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(&fl.name).monospace().small());
                        ui.label(fmt_bytes(fl.size));
                        if ui.small_button("Open").clicked() {
                            reveal_in_explorer(&fl.path);
                        }
                    });
                }
            }
        });
    }

    fn render_duplicates_tab(&mut self, ui: &mut egui::Ui) {
        let Some(s) = &self.snapshot else {
            return;
        };
        let q = self.filter.to_ascii_lowercase();

        let mut new_prop: Option<(String, String, u64, usize)> = None;

        card_frame(BORDER).show(ui, |ui| {
            ui.label(
                RichText::new(format!(
                    "Overlapping / Duplicate Folder Pairs ({})",
                    s.duplicates.overlapping_folders.len()
                ))
                .size(15.0)
                .strong(),
            );
            for pair in s.duplicates.overlapping_folders.iter().take(30) {
                if !q.is_empty()
                    && !pair.dir_a.to_ascii_lowercase().contains(&q)
                    && !pair.dir_b.to_ascii_lowercase().contains(&q)
                {
                    continue;
                }
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new(fmt_bytes(pair.shared_bytes)).strong().color(ACCENT));
                    ui.label(format!("({} files)", pair.shared_files));
                    ui.label(RichText::new(&pair.dir_a).monospace().small().color(GREEN));
                    ui.label("<->");
                    ui.label(RichText::new(&pair.dir_b).monospace().small());
                    if ui.small_button("Propose").clicked() {
                        new_prop = Some((
                            pair.dir_a.clone(),
                            pair.dir_b.clone(),
                            pair.shared_bytes,
                            pair.shared_files,
                        ));
                    }
                });
            }
        });
        ui.add_space(8.0);

        if let Some((da, db, sb, sf)) = new_prop {
            let _ = add_proposal(
                &self.data_dir,
                format!("Deduplicate overlapping folder ({})", fmt_bytes(sb)),
                "review".to_string(),
                vec![db],
                Some(da.clone()),
                sb,
                format!("Shares {} identical files with {}.", sf, da),
                None,
                "user".to_string(),
            );
            self.proposals = load_proposals(&self.data_dir);
            self.tab = Tab::Proposals;
            self.banner = Some(("Added deduplication proposal.".to_string(), false));
            return;
        }

        for (title, list) in [
            (
                format!(
                    "Cross-Drive User Exact Duplicates ({})",
                    fmt_bytes(s.duplicates.summary.cross_drive_reclaimable_bytes)
                ),
                &s.duplicates.cross_drive_user,
            ),
            (
                format!(
                    "Same-Drive User Exact Duplicates ({})",
                    fmt_bytes(s.duplicates.summary.same_drive_reclaimable_bytes)
                ),
                &s.duplicates.same_drive_user,
            ),
        ] {
            card_frame(BORDER).show(ui, |ui| {
                ui.label(RichText::new(&title).size(15.0).strong());
                for (idx, g) in list.iter().take(35).enumerate() {
                    if !q.is_empty()
                        && !g.name.to_ascii_lowercase().contains(&q)
                        && !g.suggested_keep.to_ascii_lowercase().contains(&q)
                    {
                        continue;
                    }
                    egui::CollapsingHeader::new(format!(
                        "{} · {} copies · {} reclaimable",
                        g.name,
                        g.count,
                        fmt_bytes(g.reclaimable_bytes)
                    ))
                    .id_salt(("dup_group", &title, idx, &g.name, &g.suggested_keep))
                    .show(ui, |ui| {
                        ui.label(
                            RichText::new(format!("KEEP: {}", g.suggested_keep))
                                .monospace()
                                .small()
                                .color(GREEN),
                        );
                        for c in &g.copies {
                            if c.path != g.suggested_keep {
                                ui.horizontal_wrapped(|ui| {
                                    ui.label(RichText::new(&c.path).monospace().small().color(MUTED));
                                    if ui.small_button("Open").clicked() {
                                        reveal_in_explorer(&c.path);
                                    }
                                });
                            }
                        }
                    });
                }
            });
            ui.add_space(8.0);
        }
    }

    fn render_caches_tab(&self, ui: &mut egui::Ui) {
        let Some(s) = &self.snapshot else {
            return;
        };
        let q = self.filter.to_ascii_lowercase();

        card_frame(BORDER).show(ui, |ui| {
            ui.label(
                RichText::new(format!(
                    "Safe / Low-Risk Caches & Temp ({})",
                    fmt_bytes(s.safe_reclaimable.total_bytes)
                ))
                .size(15.0)
                .strong(),
            );
            for cat in &s.safe_reclaimable.categories {
                egui::CollapsingHeader::new(format!(
                    "{} — {} ({} files)",
                    cat.category,
                    fmt_bytes(cat.bytes),
                    cat.files
                ))
                .id_salt(("cache_cat", &cat.category))
                .show(ui, |ui| {
                    for loc in &cat.top_locations {
                        if !q.is_empty() && !loc.path.to_ascii_lowercase().contains(&q) {
                            continue;
                        }
                        ui.horizontal_wrapped(|ui| {
                            ui.label(RichText::new(fmt_bytes(loc.bytes)).strong());
                            ui.label(RichText::new(&loc.path).monospace().small());
                            if ui.small_button("Open").clicked() {
                                reveal_in_explorer(&loc.path);
                            }
                        });
                    }
                });
            }
        });
        ui.add_space(8.0);

        card_frame(BORDER).show(ui, |ui| {
            ui.label(
                RichText::new(format!(
                    "Heavy Dev Build Folders ({})",
                    fmt_bytes(s.review_candidates.dev_build_bytes)
                ))
                .size(15.0)
                .strong(),
            );
            for f in &s.review_candidates.dev_build_folders {
                if !q.is_empty() && !f.path.to_ascii_lowercase().contains(&q) {
                    continue;
                }
                ui.horizontal(|ui| {
                    pill(ui, &f.kind, AMBER);
                    ui.label(RichText::new(fmt_bytes(f.bytes)).strong());
                    ui.label(RichText::new(&f.path).monospace().small());
                    ui.label(RichText::new(format_unix_ts(f.max_mtime).get(..10).unwrap_or("-")).color(MUTED));
                    if ui.small_button("Open").clicked() {
                        reveal_in_explorer(&f.path);
                    }
                });
            }
        });
        ui.add_space(8.0);

        card_frame(BORDER).show(ui, |ui| {
            ui.label(
                RichText::new(format!(
                    "Multi-Version Software ({}) & Archive+Extracted Pairs ({})",
                    fmt_bytes(s.review_candidates.multi_version_reclaimable_bytes),
                    fmt_bytes(s.review_candidates.archive_extracted_reclaimable_bytes)
                ))
                .size(15.0)
                .strong(),
            );
            for g in &s.review_candidates.multi_version_groups {
                egui::CollapsingHeader::new(format!(
                    "{} — {} reclaimable",
                    g.product_key,
                    fmt_bytes(g.reclaimable_bytes)
                ))
                .id_salt(("multi_ver", &g.product_key))
                .show(ui, |ui| {
                    for it in &g.items {
                        ui.label(
                            RichText::new(format!("{} ({}) — {}", it.path, it.version, fmt_bytes(it.size)))
                                .monospace()
                                .small(),
                        );
                    }
                });
            }
            for a in &s.review_candidates.archive_extracted_pairs {
                ui.label(
                    RichText::new(format!(
                        "{} ({}) -> extracted {}",
                        a.archive_path,
                        fmt_bytes(a.archive_size),
                        a.folder_path
                    ))
                    .monospace()
                    .small(),
                );
            }
        });
        ui.add_space(8.0);

        card_frame(BORDER).show(ui, |ui| {
            ui.label(RichText::new("System & Virtual Memory (Protected — Do Not Delete Manually)").size(15.0).strong());
            ui.label(format!("C:\\hiberfil.sys: {}", fmt_bytes(s.system_info.hiberfil_bytes)));
            ui.label(format!("C:\\pagefile.sys: {}", fmt_bytes(s.system_info.pagefile_bytes)));
            ui.label(format!("C:\\swapfile.sys: {}", fmt_bytes(s.system_info.swapfile_bytes)));
            ui.label(format!("C:\\Windows\\WinSxS (logical): {}", fmt_bytes(s.system_info.winsxs_bytes)));
            ui.label(format!("C:\\Windows\\Installer: {}", fmt_bytes(s.system_info.windows_installer_bytes)));
        });
    }

    fn render_confirm_modal(&mut self, ctx: &egui::Context) {
        let Some(mut modal) = self.confirm_modal.take() else {
            return;
        };
        let mut keep_open = true;
        let mut cancel_clicked = false;
        let mut execute_now = false;

        egui::Window::new("Confirm Cleanup Action")
            .collapsible(false)
            .resizable(true)
            .default_width(680.0)
            .open(&mut keep_open)
            .show(ctx, |ui| {
                let total_bytes: u64 = modal.proposals.iter().map(|p| p.estimated_bytes).sum();
                let total_paths: usize = modal.proposals.iter().map(|p| p.paths.len()).sum();

                ui.label(
                    RichText::new(format!(
                        "About to clean {} proposal(s) ({} target path(s), est. {})",
                        modal.proposals.len(),
                        total_paths,
                        fmt_bytes(total_bytes)
                    ))
                    .strong(),
                );
                ui.add_space(6.0);

                ui.horizontal(|ui| {
                    ui.radio_value(
                        &mut modal.permanent,
                        false,
                        "Move to Windows Recycle Bin (Recommended — Reversible)",
                    );
                    ui.radio_value(
                        &mut modal.permanent,
                        true,
                        "Permanently Delete (Bypass Recycle Bin — for huge >50 GB files)",
                    );
                });
                if modal.permanent {
                    ui.label(
                        RichText::new("WARNING: Permanent deletion skips the Recycle Bin and cannot be undone.")
                            .color(ROSE)
                            .strong(),
                    );
                }
                ui.add_space(6.0);

                let mut any_valid = false;
                egui::ScrollArea::vertical().max_height(260.0).show(ui, |ui| {
                    for p in &modal.proposals {
                        ui.label(RichText::new(&p.title).strong());
                        for path in &p.paths {
                            ui.horizontal(|ui| {
                                match validate_path_safe(path) {
                                    Ok(()) => {
                                        any_valid = true;
                                        pill(ui, if modal.permanent { "DELETE" } else { "RECYCLE" }, if modal.permanent { ROSE } else { GREEN });
                                    }
                                    Err(err) => {
                                        pill(ui, "BLOCKED", ROSE);
                                        ui.label(RichText::new(err).small().color(ROSE));
                                    }
                                }
                                ui.label(RichText::new(path).monospace().small());
                            });
                        }
                        ui.add_space(4.0);
                    }
                });

                ui.separator();
                ui.checkbox(
                    &mut modal.confirmed,
                    "I have reviewed the paths above and confirm I want to clean them",
                );
                ui.add_space(8.0);

                ui.horizontal(|ui| {
                    if ui.button("Cancel").clicked() {
                        cancel_clicked = true;
                    }
                    let btn_txt = if modal.permanent {
                        "Confirm Permanent Delete"
                    } else {
                        "Confirm & Move to Recycle Bin"
                    };
                    let btn_fill = if modal.permanent { ROSE } else { GREEN };
                    let btn = egui::Button::new(RichText::new(btn_txt).strong().color(Color32::from_rgb(8, 18, 38)))
                        .fill(btn_fill);
                    if ui.add_enabled(modal.confirmed && any_valid, btn).clicked() {
                        execute_now = true;
                        cancel_clicked = true;
                    }
                });
            });

        if cancel_clicked {
            keep_open = false;
        }

        if execute_now {
            logger::info(&format!(
                "Executing cleanup for {} proposal(s) (permanent={})",
                modal.proposals.len(),
                modal.permanent
            ));
            self.was_cleaning = true;
            self.show_clean_summary = false;
            execute_proposals_bg(
                self.data_dir.clone(),
                modal.proposals,
                modal.permanent,
                Arc::clone(&self.clean_progress),
            );
        } else if keep_open {
            self.confirm_modal = Some(modal);
        }
    }

    fn render_script_modal(&mut self, ctx: &egui::Context) {
        let Some(script) = self.script_modal.clone() else {
            return;
        };
        let mut open = true;
        egui::Window::new("Recycle-Bin PowerShell Script Preview (Dry-Run by Default)")
            .default_width(760.0)
            .open(&mut open)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    if ui.button("Copy to Clipboard").clicked() {
                        ctx.copy_text(script.clone());
                        self.banner = Some(("Copied script to clipboard.".to_string(), false));
                    }
                });
                egui::ScrollArea::vertical().max_height(380.0).show(ui, |ui| {
                    let mut buf = script.clone();
                    ui.add(
                        egui::TextEdit::multiline(&mut buf)
                            .code_editor()
                            .desired_width(f32::INFINITY),
                    );
                });
            });
        if !open {
            self.script_modal = None;
        }
    }

    fn render_llm_modal(&mut self, ctx: &egui::Context) {
        if !self.llm_open {
            return;
        }
        let mut open = self.llm_open;
        let running = { self.llm_job.lock().running };

        egui::Window::new("AI Cleanup Assistant")
            .default_width(540.0)
            .open(&mut open)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label("Provider:");
                    egui::ComboBox::from_id_salt("llm_provider")
                        .selected_text(match self.llm_provider {
                            LlmProvider::Ollama => "Ollama (Local)",
                            LlmProvider::OpenAiCompat => "OpenAI / LM Studio / OpenRouter",
                            LlmProvider::Gemini => "Google Gemini API",
                        })
                        .show_ui(ui, |ui| {
                            if ui.selectable_value(&mut self.llm_provider, LlmProvider::Ollama, "Ollama (Local)").clicked() {
                                self.llm_endpoint = "http://localhost:11434/v1/chat/completions".to_string();
                                self.llm_model = "qwen2.5:14b".to_string();
                            }
                            if ui.selectable_value(&mut self.llm_provider, LlmProvider::OpenAiCompat, "OpenAI / LM Studio / OpenRouter").clicked() {
                                self.llm_endpoint = "https://api.openai.com/v1/chat/completions".to_string();
                                self.llm_model = "gpt-4o-mini".to_string();
                            }
                            if ui.selectable_value(&mut self.llm_provider, LlmProvider::Gemini, "Google Gemini API").clicked() {
                                self.llm_endpoint = "https://generativelanguage.googleapis.com/v1beta".to_string();
                                self.llm_model = "gemini-2.5-flash".to_string();
                            }
                        });
                });

                ui.label("Endpoint URL:");
                ui.add(egui::TextEdit::singleline(&mut self.llm_endpoint).desired_width(f32::INFINITY));
                ui.label("Model:");
                ui.add(egui::TextEdit::singleline(&mut self.llm_model).desired_width(f32::INFINITY));
                ui.label("API Key (leave blank for local Ollama):");
                ui.add(egui::TextEdit::singleline(&mut self.llm_api_key).password(true).desired_width(f32::INFINITY));
                ui.label("Goal:");
                ui.add(egui::TextEdit::multiline(&mut self.llm_goal).desired_rows(3).desired_width(f32::INFINITY));

                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.add_enabled(!running, egui::Button::new("Run LLM Analysis")).clicked() {
                        self.start_llm_job();
                    }
                    if running {
                        ui.spinner();
                        ui.label("Waiting for LLM response...");
                    }
                });
            });

        self.llm_open = open;
    }

    fn render_update_modal(&mut self, ctx: &egui::Context) {
        if !self.update_modal_open {
            return;
        }
        let Some(release) = self.available_update.clone() else {
            self.update_modal_open = false;
            return;
        };

        let install_st = self.update_install_state.lock().clone();
        let mut close_modal = false;
        let mut skip_version = false;
        let mut start_install = false;

        if !install_st.running && ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            close_modal = true;
        }

        let screen = ctx.screen_rect();
        egui::Area::new(egui::Id::new("update_modal_backdrop"))
            .order(egui::Order::Middle)
            .fixed_pos(screen.min)
            .show(ctx, |ui| {
                let (rect, resp) = ui.allocate_exact_size(screen.size(), egui::Sense::click());
                ui.painter().rect_filled(
                    rect,
                    CornerRadius::ZERO,
                    Color32::from_rgba_unmultiplied(6, 9, 14, 175),
                );
                if resp.clicked() && !install_st.running {
                    close_modal = true;
                }
            });

        let modal_frame = egui::Frame::window(&ctx.style())
            .fill(Color32::from_rgb(17, 22, 31))
            .stroke(Stroke::new(1.0_f32, Color32::from_rgb(48, 59, 80)))
            .corner_radius(CornerRadius::same(12))
            .inner_margin(egui::Margin::symmetric(22, 20));

        egui::Window::new("Update Available")
            .order(egui::Order::Foreground)
            .title_bar(false)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
            .default_width(520.0)
            .min_width(520.0)
            .max_width(520.0)
            .frame(modal_frame)
            .show(ctx, |ui| {
                let published = if release.published_at.is_empty() {
                    "Unknown date".to_string()
                } else {
                    release
                        .published_at
                        .split('T')
                        .next()
                        .unwrap_or(&release.published_at)
                        .to_string()
                };
                let size_str = if release.exe_size > 0 {
                    fmt_bytes(release.exe_size)
                } else {
                    "Unknown size".to_string()
                };

                ui.horizontal(|ui| {
                    if let Some(tex) = &self.brand_icon {
                        ui.add(egui::Image::new(tex).fit_to_exact_size(egui::vec2(32.0, 32.0)));
                        ui.add_space(10.0);
                    }
                    ui.vertical(|ui| {
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new("Update Available")
                                    .size(16.5)
                                    .strong()
                                    .color(Color32::WHITE),
                            );
                            pill(ui, &release.tag_name, GREEN);
                        });
                        ui.add_space(2.0);
                        ui.label(
                            RichText::new(format!(
                                "Installed v{}  ·  Published {}  ·  {}",
                                updater::CURRENT_VERSION,
                                published,
                                size_str
                            ))
                            .small()
                            .color(MUTED),
                        );
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::TOP), |ui| {
                        if ui
                            .add_enabled(
                                !install_st.running,
                                egui::Button::new(RichText::new("×").size(15.0).color(MUTED))
                                    .fill(Color32::TRANSPARENT)
                                    .stroke(Stroke::NONE),
                            )
                            .on_hover_text("Close")
                            .clicked()
                        {
                            close_modal = true;
                        }
                    });
                });

                ui.add_space(14.0);
                ui.label(
                    RichText::new("Release Notes")
                        .size(13.0)
                        .strong()
                        .color(Color32::WHITE),
                );
                ui.add_space(6.0);
                render_release_notes(ui, &release.body, &release.html_url);

                if install_st.running {
                    ui.add_space(12.0);
                    egui::Frame::default()
                        .fill(Color32::from_rgba_unmultiplied(
                            ACCENT.r(),
                            ACCENT.g(),
                            ACCENT.b(),
                            20,
                        ))
                        .stroke(Stroke::new(
                            1.0_f32,
                            Color32::from_rgba_unmultiplied(
                                ACCENT.r(),
                                ACCENT.g(),
                                ACCENT.b(),
                                90,
                            ),
                        ))
                        .corner_radius(CornerRadius::same(8))
                        .inner_margin(egui::Margin::symmetric(12, 10))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.spinner();
                                ui.add_space(4.0);
                                ui.label(
                                    RichText::new(&install_st.message)
                                        .strong()
                                        .color(ACCENT),
                                );
                            });
                        });
                } else if let Some(err) = &install_st.error {
                    ui.add_space(12.0);
                    egui::Frame::default()
                        .fill(Color32::from_rgba_unmultiplied(
                            ROSE.r(),
                            ROSE.g(),
                            ROSE.b(),
                            20,
                        ))
                        .stroke(Stroke::new(
                            1.0_f32,
                            Color32::from_rgba_unmultiplied(
                                ROSE.r(),
                                ROSE.g(),
                                ROSE.b(),
                                110,
                            ),
                        ))
                        .corner_radius(CornerRadius::same(8))
                        .inner_margin(egui::Margin::symmetric(12, 10))
                        .show(ui, |ui| {
                            ui.add(egui::Label::new(RichText::new(err).color(ROSE)).wrap());
                        });
                }

                ui.add_space(16.0);
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(
                            !install_st.running,
                            egui::Button::new(
                                RichText::new(format!("Skip v{}", release.version)).color(MUTED),
                            )
                            .fill(Color32::TRANSPARENT)
                            .stroke(Stroke::NONE),
                        )
                        .clicked()
                    {
                        skip_version = true;
                    }
                    if ui
                        .add_enabled(
                            !install_st.running,
                            egui::Button::new(RichText::new("GitHub").color(MUTED))
                                .fill(Color32::TRANSPARENT)
                                .stroke(Stroke::NONE),
                        )
                        .on_hover_text("Open release page on GitHub")
                        .clicked()
                    {
                        ctx.open_url(egui::OpenUrl::new_tab(&release.html_url));
                    }

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let can_install = !install_st.running && release.exe_download_url.is_some();
                        let install_btn = egui::Button::new(
                            RichText::new("Update & Restart")
                                .strong()
                                .color(Color32::from_rgb(8, 18, 38)),
                        )
                        .fill(GREEN);
                        if ui.add_enabled(can_install, install_btn).clicked() {
                            start_install = true;
                        }
                        if ui
                            .add_enabled(!install_st.running, egui::Button::new("Later"))
                            .clicked()
                        {
                            close_modal = true;
                        }
                    });
                });
            });

        if start_install {
            logger::info(&format!("Installing update v{}...", release.version));
            {
                let mut st = self.update_install_state.lock();
                st.error = None;
            }
            updater::install_update_bg(release, Arc::clone(&self.update_install_state));
        } else if skip_version {
            match updater::save_skipped_version(&self.data_dir, &release.version) {
                Ok(()) => {
                    self.banner = Some((
                        format!("Skipped update v{} (you can still update from the top bar).", release.version),
                        false,
                    ));
                }
                Err(e) => {
                    self.banner = Some((format!("Could not save skipped version: {}", e), true));
                }
            }
            self.update_modal_open = false;
        } else if close_modal {
            self.update_modal_open = false;
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum WindowControlKind {
    Minimize,
    MaximizeRestore,
    Close,
}

fn handle_frameless_window_chrome(ctx: &egui::Context) {
    let is_maximized = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
    if is_maximized {
        return;
    }

    let screen = ctx.screen_rect();
    ctx.layer_painter(egui::LayerId::new(
        egui::Order::Foreground,
        egui::Id::new("frameless_window_border"),
    ))
    .rect_stroke(
        screen.shrink(0.5),
        CornerRadius::ZERO,
        Stroke::new(1.0_f32, BORDER),
        egui::StrokeKind::Inside,
    );

    let Some(pos) = ctx.input(|i| i.pointer.hover_pos()) else {
        return;
    };

    let m = 5.0;
    let left = pos.x <= screen.left() + m;
    let right = pos.x >= screen.right() - m;
    let top = pos.y <= screen.top() + m;
    let bottom = pos.y >= screen.bottom() - m;

    let dir = match (left, right, top, bottom) {
        (true, _, true, _) => Some((egui::ResizeDirection::NorthWest, egui::CursorIcon::ResizeNwSe)),
        (_, true, true, _) => Some((egui::ResizeDirection::NorthEast, egui::CursorIcon::ResizeNeSw)),
        (true, _, _, true) => Some((egui::ResizeDirection::SouthWest, egui::CursorIcon::ResizeNeSw)),
        (_, true, _, true) => Some((egui::ResizeDirection::SouthEast, egui::CursorIcon::ResizeNwSe)),
        (true, _, _, _) => Some((egui::ResizeDirection::West, egui::CursorIcon::ResizeHorizontal)),
        (_, true, _, _) => Some((egui::ResizeDirection::East, egui::CursorIcon::ResizeHorizontal)),
        (_, _, true, _) => Some((egui::ResizeDirection::North, egui::CursorIcon::ResizeVertical)),
        (_, _, _, true) => Some((egui::ResizeDirection::South, egui::CursorIcon::ResizeVertical)),
        _ => None,
    };

    if let Some((resize_dir, cursor)) = dir {
        ctx.set_cursor_icon(cursor);
        if ctx.input(|i| i.pointer.primary_pressed()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::BeginResize(resize_dir));
        }
    }
}

fn window_control_button(
    ui: &mut egui::Ui,
    kind: WindowControlKind,
    is_maximized: bool,
) -> egui::Response {
    let desired = egui::vec2(36.0, 28.0);
    let (rect, resp) = ui.allocate_exact_size(desired, egui::Sense::click());
    if ui.is_rect_visible(rect) {
        let hovered = resp.hovered();
        if hovered {
            let bg = if kind == WindowControlKind::Close {
                Color32::from_rgb(220, 38, 38)
            } else {
                Color32::from_rgb(38, 47, 64)
            };
            ui.painter().rect_filled(rect, CornerRadius::same(4), bg);
        }
        let fg = if hovered { Color32::WHITE } else { MUTED };
        let stroke = Stroke::new(1.35_f32, fg);
        let c = rect.center();
        let p = ui.painter();

        match kind {
            WindowControlKind::Minimize => {
                p.line_segment(
                    [egui::pos2(c.x - 5.0, c.y + 1.0), egui::pos2(c.x + 5.0, c.y + 1.0)],
                    stroke,
                );
            }
            WindowControlKind::MaximizeRestore => {
                if is_maximized {
                    let front = egui::Rect::from_center_size(
                        egui::pos2(c.x - 1.2, c.y + 1.2),
                        egui::vec2(8.0, 8.0),
                    );
                    let back_offset = egui::vec2(2.4, -2.4);
                    p.line_segment(
                        [
                            front.left_top() + egui::vec2(0.0, back_offset.y),
                            front.right_top() + back_offset,
                        ],
                        stroke,
                    );
                    p.line_segment(
                        [
                            front.right_top() + back_offset,
                            front.right_bottom() + back_offset,
                        ],
                        stroke,
                    );
                    p.rect_stroke(front, CornerRadius::ZERO, stroke, egui::StrokeKind::Middle);
                } else {
                    let sq = egui::Rect::from_center_size(c, egui::vec2(10.0, 10.0));
                    p.rect_stroke(sq, CornerRadius::ZERO, stroke, egui::StrokeKind::Middle);
                }
            }
            WindowControlKind::Close => {
                let r = 4.5;
                p.line_segment([egui::pos2(c.x - r, c.y - r), egui::pos2(c.x + r, c.y + r)], stroke);
                p.line_segment([egui::pos2(c.x + r, c.y - r), egui::pos2(c.x - r, c.y + r)], stroke);
            }
        }
    }
    resp
}

fn clean_release_bullet(raw: &str) -> String {
    if let Some(by_idx) = raw.find(" by @") {
        let tail = &raw[by_idx..];
        if let Some(pull_pos) = tail.rfind("/pull/") {
            let pr_num: String = tail[pull_pos + 6..]
                .chars()
                .take_while(|c| c.is_ascii_digit())
                .collect();
            if !pr_num.is_empty() {
                return format!("{} (#{})", raw[..by_idx].trim_end(), pr_num);
            }
        }
    }
    raw.to_string()
}

fn render_release_notes(ui: &mut egui::Ui, body: &str, html_url: &str) {
    egui::Frame::default()
        .fill(Color32::from_rgb(12, 16, 24))
        .stroke(Stroke::new(1.0_f32, BORDER))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(egui::Margin::symmetric(14, 12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            egui::ScrollArea::vertical()
                .auto_shrink([false, true])
                .max_height(210.0)
                .show(ui, |ui| {
                    let trimmed = body.trim();
                    if trimmed.is_empty() {
                        ui.label(RichText::new("See release notes on GitHub.").color(MUTED));
                        return;
                    }
                    for line in trimmed.lines() {
                        let t = line.trim();
                        if t.is_empty() {
                            ui.add_space(4.0);
                            continue;
                        }
                        if let Some(heading) = t.strip_prefix("### ").or_else(|| t.strip_prefix("## ")) {
                            ui.label(RichText::new(heading).strong().color(Color32::WHITE));
                            ui.add_space(4.0);
                        } else if let Some(bullet) = t.strip_prefix("* ").or_else(|| t.strip_prefix("- ")) {
                            let clean = clean_release_bullet(bullet);
                            ui.horizontal_top(|ui| {
                                ui.label(RichText::new("•").color(ACCENT));
                                ui.add(egui::Label::new(RichText::new(clean).color(Color32::from_rgb(226, 232, 240))).wrap());
                            });
                            ui.add_space(3.0);
                        } else if let Some(rest) = t.strip_prefix("**Full Changelog**:") {
                            ui.add_space(4.0);
                            let url = rest.trim();
                            let target = if url.starts_with("https://") {
                                url
                            } else {
                                html_url
                            };
                            ui.hyperlink_to(
                                RichText::new("View full changelog on GitHub")
                                    .small()
                                    .color(ACCENT),
                                target,
                            );
                        } else {
                            ui.add(egui::Label::new(RichText::new(t).color(MUTED)).wrap());
                        }
                    }
                });
        });
}

fn draw_folder_icon(ui: &mut egui::Ui) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(14.0, 12.0), egui::Sense::hover());
    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        let tab = egui::Rect::from_min_max(
            egui::pos2(rect.left(), rect.top() + 1.0),
            egui::pos2(rect.left() + 6.0, rect.top() + 4.0),
        );
        let body = egui::Rect::from_min_max(
            egui::pos2(rect.left(), rect.top() + 3.0),
            egui::pos2(rect.right(), rect.bottom() - 1.0),
        );
        p.rect_filled(tab, CornerRadius::same(1), AMBER);
        p.rect_filled(body, CornerRadius::same(2), AMBER);
    }
}

fn display_proposal_title(title: &str, estimated_bytes: u64) -> String {
    let size_str = fmt_bytes(estimated_bytes);
    let exact_suffix = format!(" ({})", size_str);
    if let Some(stripped) = title.strip_suffix(&exact_suffix) {
        return stripped.trim_end().to_string();
    }
    let shared_prefix = format!("({} shared across ", size_str);
    if title.contains(&shared_prefix) {
        return title.replace(&shared_prefix, "(shared across ");
    }
    title.to_string()
}

fn card_frame(border_color: Color32) -> egui::Frame {
    egui::Frame::default()
        .fill(CARD_BG)
        .stroke(Stroke::new(1.0_f32, border_color))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(egui::Margin::symmetric(16, 14))
}

fn pill(ui: &mut egui::Ui, text: &str, color: Color32) {
    egui::Frame::default()
        .fill(Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 28))
        .stroke(Stroke::NONE)
        .corner_radius(CornerRadius::same(4))
        .inner_margin(egui::Margin::symmetric(7, 2))
        .show(ui, |ui| {
            ui.label(RichText::new(text).small().strong().color(color));
        });
}

fn render_scan_progress_panel(ui: &mut egui::Ui, st: &crate::model::ScanStatus) {
    let border = if st.phase == "error" { ROSE } else { ACCENT };
    card_frame(border).show(ui, |ui| {
        ui.horizontal(|ui| {
            let label = match st.phase.as_str() {
                "scanning" => "SCANNING DRIVES",
                "hashing_partial" => "QUICK CHECK",
                "hashing_full" => "DEEP VERIFY",
                "analyzing" => "ANALYZING",
                "saving" => "SAVING",
                "error" => "ERROR",
                _ => "SCANNING",
            };
            pill(ui, label, border);
            ui.label(RichText::new(&st.message).strong());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let secs = st.elapsed_seconds as u64;
                ui.label(RichText::new(format!("{:.1}% · {:02}:{:02}", st.percent, secs / 60, secs % 60)).strong());
            });
        });
        ui.add_space(6.0);
        let frac = (st.percent as f32 / 100.0).clamp(0.0, 1.0);
        ui.add(egui::ProgressBar::new(frac).animate(st.running));
        if st.files_scanned > 0 || st.hash_total > 0 {
            ui.add_space(4.0);
            let mut parts = Vec::new();
            if st.files_scanned > 0 {
                parts.push(format!("{} files ({})", st.files_scanned, fmt_bytes(st.bytes_scanned)));
            }
            if st.hash_total > 0 {
                if st.hash_bytes_total > 0 {
                    parts.push(format!(
                        "Hashed {} / {} ({} / {})",
                        st.hash_done,
                        st.hash_total,
                        fmt_bytes(st.hash_bytes_done),
                        fmt_bytes(st.hash_bytes_total)
                    ));
                } else {
                    parts.push(format!("Hashed {} / {} candidates", st.hash_done, st.hash_total));
                }
            }
            ui.label(RichText::new(parts.join(" · ")).small().color(MUTED));
        }
    });
}

fn render_clean_progress_panel(
    ui: &mut egui::Ui,
    st: &CleanProgressState,
    dismiss_clicked: &mut bool,
    rescan_clicked: &mut bool,
) {
    let border = if st.failed > 0 { AMBER } else { GREEN };
    card_frame(border).show(ui, |ui| {
        ui.horizontal(|ui| {
            pill(ui, if st.running { "CLEANING" } else { "CLEANUP DONE" }, border);
            if st.running {
                ui.label(
                    RichText::new(format!(
                        "Cleaning {} / {}: {}",
                        st.done, st.total, st.current_path
                    ))
                    .strong(),
                );
            } else {
                ui.label(
                    RichText::new(format!(
                        "Completed: {} succeeded ({} reclaimed), {} missing, {} failed/blocked",
                        st.succeeded,
                        fmt_bytes(st.reclaimed_bytes),
                        st.skipped_missing,
                        st.failed
                    ))
                    .strong(),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("Dismiss").clicked() {
                        *dismiss_clicked = true;
                    }
                    if ui.button("Re-Scan Drives").clicked() {
                        *rescan_clicked = true;
                    }
                });
            }
        });
        let frac = if st.total > 0 {
            st.done as f32 / st.total as f32
        } else {
            1.0
        };
        ui.add(egui::ProgressBar::new(frac).animate(st.running));
        if !st.results.is_empty() {
            ui.collapsing(format!("Execution log ({} entries)", st.results.len()), |ui| {
                for r in &st.results {
                    ui.label(
                        RichText::new(format!("[{}] {} — {} ({})", r.status.to_ascii_uppercase(), r.path, r.detail, fmt_bytes(r.bytes)))
                            .monospace()
                            .small(),
                    );
                }
            });
        }
    });
}

#[cfg(test)]
mod tests {
    use super::load_app_icon;

    #[test]
    fn app_icon_decodes_as_256x256_rgba() {
        let icon = load_app_icon().expect("embedded assets/icon.png should decode");
        assert_eq!(icon.width, 256);
        assert_eq!(icon.height, 256);
        assert_eq!(icon.rgba.len(), 256 * 256 * 4);
    }

    #[test]
    fn gui_strings_use_only_verified_font_glyphs() {
        const ALLOWED: &[char] = &['·', '×', '—', '•', '…'];
        let src = include_str!("gui.rs");
        for (idx, line) in src.lines().enumerate() {
            if line.trim_start().starts_with("#[cfg(test)]") {
                break;
            }
            if line.trim_start().starts_with("//") {
                continue;
            }
            for ch in line.chars().filter(|c| !c.is_ascii()) {
                assert!(
                    ALLOWED.contains(&ch),
                    "Unverified non-ASCII glyph '{}' (U+{:04X}) in src/gui.rs:{}: {}",
                    ch,
                    ch as u32,
                    idx + 1,
                    line.trim()
                );
            }
        }
    }
}
