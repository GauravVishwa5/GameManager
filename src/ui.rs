use crate::icon_extract::extract_best_logo;
use crate::models::{GameCategory, GameEntry, HardwareStats, LibraryStore};
use crate::optimizer::{
    apply_fix, build_antigravity_prompt, run_diagnostics, Finding, FixAction, OptimizerReport,
    Severity,
};
use crate::system_ops::{
    create_desktop_shortcut, format_playtime, is_nvidia_forced, launch_and_track, load_store,
    now_unix_secs, open_file_default, open_path, poll_hardware_stats, save_store, scan_known_games,
    set_nvidia_forced,
};
use eframe::egui::{
    self, Color32, ColorImage, FontId, Rect, RichText, Rounding, Stroke, TextureHandle,
    TextureOptions, Vec2,
};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};
use sysinfo::System;

// Palette
const BG_APP: Color32 = Color32::from_rgb(11, 14, 20);
const BG_CHROME: Color32 = Color32::from_rgb(15, 19, 27);
const BG_CARD: Color32 = Color32::from_rgb(20, 25, 36);
const BG_SURFACE: Color32 = Color32::from_rgb(26, 33, 47);
const BORDER_SUBTLE: Color32 = Color32::from_rgb(33, 42, 59);
const BORDER_CARD: Color32 = Color32::from_rgb(41, 52, 72);
const TEXT_PRIMARY: Color32 = Color32::from_rgb(241, 245, 249);
const TEXT_SECONDARY: Color32 = Color32::from_rgb(148, 163, 184);
const TEXT_MUTED: Color32 = Color32::from_rgb(100, 116, 139);
const ACCENT_BLUE: Color32 = Color32::from_rgb(37, 99, 235);
const ACCENT_GREEN: Color32 = Color32::from_rgb(34, 197, 94);
const ACCENT_AMBER: Color32 = Color32::from_rgb(245, 158, 11);
const ACCENT_RED: Color32 = Color32::from_rgb(239, 68, 68);
const ACCENT_SKY: Color32 = Color32::from_rgb(56, 189, 248);

#[derive(PartialEq, Eq, Clone, Copy)]
enum FilterTab {
    All,
    PcGame,
    Emulator,
    Roblox,
}

struct EditModal {
    editing_id: Option<String>,
    name: String,
    exe_path: String,
    working_dir: String,
    args: String,
    config_path: String,
    category: GameCategory,
}

#[derive(Clone)]
struct CachedLogo {
    tex: TextureHandle,
    width: u32,
    height: u32,
    tint: Option<Color32>,
    is_light_bg: bool,
}

pub struct GameManagerApp {
    store: LibraryStore,
    stats: HardwareStats,
    rx_stats: Receiver<HardwareStats>,
    rx_game_done: Receiver<(String, u64)>,
    tx_game_done: Sender<(String, u64)>,
    running_ids: HashSet<String>,
    gpu_forced_cache: HashMap<String, bool>,
    cover_textures: HashMap<String, Option<TextureHandle>>,
    logo_textures: HashMap<String, Option<CachedLogo>>,
    app_logo: Option<TextureHandle>,
    search_query: String,
    filter: FilterTab,
    status_msg: String,
    status_time: Instant,
    edit_modal: Option<EditModal>,
    optimizer_report: Option<OptimizerReport>,
    last_gpu_check: Instant,
}

impl GameManagerApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        apply_dark_theme(&cc.egui_ctx);

        let mut store = load_store();
        if store.games.is_empty() {
            store.games = scan_known_games(&store.settings.scan_dirs, &store.games);
            let _ = save_store(&store);
        }

        let (tx_stats, rx_stats) = mpsc::channel();
        let ctx_clone = cc.egui_ctx.clone();
        std::thread::spawn(move || {
            let mut sys = System::new();
            loop {
                let s = poll_hardware_stats(&mut sys);
                if tx_stats.send(s).is_err() {
                    break;
                }
                ctx_clone.request_repaint();
                std::thread::sleep(Duration::from_millis(2500));
            }
        });

        let (tx_game_done, rx_game_done) = mpsc::channel();

        let app_logo = image::load_from_memory(include_bytes!("../assets/game_hub.png"))
            .ok()
            .map(|img| {
                let rgba = img.to_rgba8();
                let size = [rgba.width() as usize, rgba.height() as usize];
                let ci = ColorImage::from_rgba_unmultiplied(size, rgba.as_raw());
                cc.egui_ctx
                    .load_texture("app_logo", ci, TextureOptions::LINEAR)
            });

        let mut app = Self {
            store,
            stats: HardwareStats::default(),
            rx_stats,
            rx_game_done,
            tx_game_done,
            running_ids: HashSet::new(),
            gpu_forced_cache: HashMap::new(),
            cover_textures: HashMap::new(),
            logo_textures: HashMap::new(),
            app_logo,
            search_query: String::new(),
            filter: FilterTab::All,
            status_msg: "Ready".to_string(),
            status_time: Instant::now(),
            edit_modal: None,
            optimizer_report: None,
            last_gpu_check: Instant::now() - Duration::from_secs(60),
        };
        app.refresh_gpu_cache();
        app
    }

    fn set_status(&mut self, msg: impl Into<String>) {
        self.status_msg = msg.into();
        self.status_time = Instant::now();
    }

    fn refresh_gpu_cache(&mut self) {
        self.gpu_forced_cache.clear();
        for g in &self.store.games {
            self.gpu_forced_cache
                .insert(g.id.clone(), is_nvidia_forced(&g.exe_path));
        }
        self.last_gpu_check = Instant::now();
    }

    fn load_cover_texture(
        &mut self,
        ctx: &egui::Context,
        game: &GameEntry,
    ) -> Option<TextureHandle> {
        if let Some(cached) = self.cover_textures.get(&game.id) {
            return cached.clone();
        }
        let handle = game.cover_path.as_deref().and_then(|p| {
            let bytes = std::fs::read(p).ok()?;
            let img = image::load_from_memory(&bytes).ok()?.to_rgba8();
            let size = [img.width() as usize, img.height() as usize];
            let color_image = ColorImage::from_rgba_unmultiplied(size, img.as_raw());
            Some(ctx.load_texture(format!("cover_{}", game.id), color_image, TextureOptions::LINEAR))
        });
        self.cover_textures.insert(game.id.clone(), handle.clone());
        handle
    }

    fn load_game_logo(
        &mut self,
        ctx: &egui::Context,
        game: &GameEntry,
    ) -> Option<CachedLogo> {
        if let Some(cached) = self.logo_textures.get(&game.id) {
            return cached.clone();
        }

        let mut candidate_paths: Vec<String> = vec![game.exe_path.clone()];

        if let Some(watch) = &game.watch_process_name {
            let sibling = Path::new(&game.working_dir).join(watch);
            if sibling.is_file() {
                candidate_paths.push(sibling.to_string_lossy().to_string());
            }
        }

        // For wrapper launchers like "Play Bloodborne.exe", also check "Bloodborne.exe"
        if let Some(fname) = Path::new(&game.exe_path).file_name().and_then(|n| n.to_str()) {
            if let Some(stripped) = fname.strip_prefix("Play ") {
                let sibling = Path::new(&game.working_dir).join(stripped);
                if sibling.is_file() {
                    candidate_paths.push(sibling.to_string_lossy().to_string());
                }
            }
        }

        let refs: Vec<&str> = candidate_paths.iter().map(|s| s.as_str()).collect();
        let cached = extract_best_logo(&refs).map(|logo| {
            let tex = ctx.load_texture(
                format!("logo_{}", game.id),
                logo.image,
                TextureOptions::LINEAR,
            );
            CachedLogo {
                tex,
                width: logo.width,
                height: logo.height,
                tint: logo.tint,
                is_light_bg: logo.is_light_bg,
            }
        });

        self.logo_textures.insert(game.id.clone(), cached.clone());
        cached
    }

    fn launch(&mut self, ctx: &egui::Context, game_id: &str) {
        let Some(idx) = self.store.games.iter().position(|g| g.id == game_id) else {
            return;
        };
        let game = self.store.games[idx].clone();
        match launch_and_track(
            game.clone(),
            self.store.settings.auto_force_nvidia,
            self.tx_game_done.clone(),
        ) {
            Ok(()) => {
                self.running_ids.insert(game.id.clone());
                self.store.games[idx].launch_count += 1;
                self.store.games[idx].last_played_ts = Some(now_unix_secs());
                if self.store.settings.auto_force_nvidia {
                    self.gpu_forced_cache.insert(game.id.clone(), true);
                }
                let _ = save_store(&self.store);
                self.set_status(format!("Launched {}", game.name));
                if self.store.settings.minimize_on_launch {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
                }
            }
            Err(e) => {
                self.set_status(e);
            }
        }
    }

    pub fn open_optimizer(&mut self, focus_game_id: Option<&str>) {
        self.optimizer_report = Some(run_diagnostics(&self.store, &self.stats, focus_game_id));
    }

    fn open_add_dialog(&mut self) {
        if let Some(file) = rfd::FileDialog::new()
            .add_filter("Executable", &["exe"])
            .set_title("Select Game Executable")
            .pick_file()
        {
            let exe_str = file.to_string_lossy().to_string();
            let work_dir = file
                .parent()
                .map(|p| p.to_string_lossy().to_string())
                .unwrap_or_default();
            let name = file
                .file_stem()
                .unwrap_or_default()
                .to_string_lossy()
                .to_string();
            self.edit_modal = Some(EditModal {
                editing_id: None,
                name,
                exe_path: exe_str,
                working_dir: work_dir,
                args: String::new(),
                config_path: String::new(),
                category: GameCategory::PcGame,
            });
        }
    }

    fn short_gpu_name(&self) -> String {
        let name = self.stats.gpu_name.trim();
        if name.is_empty() {
            return "GPU".to_string();
        }
        name.replace("NVIDIA GeForce ", "")
            .replace("NVIDIA ", "")
            .trim()
            .to_string()
    }

    fn gpu_tooltip(&self) -> String {
        let mut lines = Vec::new();
        if !self.stats.gpu_name.is_empty() {
            lines.push(self.stats.gpu_name.clone());
        }
        if let (Some(used), Some(total)) = (self.stats.gpu_mem_used_mb, self.stats.gpu_mem_total_mb)
        {
            lines.push(format!("VRAM: {used} / {total} MB"));
        }
        if let Some(util) = self.stats.gpu_util_pct {
            lines.push(format!("Utilization: {util}%"));
        }
        if self.stats.sw_power_cap {
            lines.push("Power cap active".to_string());
        }
        if self.stats.sw_thermal_slowdown {
            lines.push("Thermal slowdown active".to_string());
        }
        if lines.is_empty() {
            "Waiting for GPU telemetry...".to_string()
        } else {
            lines.join("\n")
        }
    }
}

impl eframe::App for GameManagerApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let mut stats_updated = false;
        while let Ok(s) = self.rx_stats.try_recv() {
            self.stats = s;
            stats_updated = true;
        }
        // If optimizer was opened before the first telemetry poll arrived, auto-refresh it once
        if stats_updated {
            if let Some(ref rep) = self.optimizer_report {
                if rep.pc_findings.is_empty() {
                    let focus = rep.focus_game_id.clone();
                    self.optimizer_report =
                        Some(run_diagnostics(&self.store, &self.stats, focus.as_deref()));
                }
            }
        }
        while let Ok((id, elapsed)) = self.rx_game_done.try_recv() {
            self.running_ids.remove(&id);
            if let Some(g) = self.store.games.iter_mut().find(|g| g.id == id) {
                g.playtime_seconds += elapsed;
                let name = g.name.clone();
                let _ = save_store(&self.store);
                self.set_status(format!("{name} closed (+{})", format_playtime(elapsed)));
            }
        }

        if self.last_gpu_check.elapsed() > Duration::from_secs(15) {
            self.refresh_gpu_cache();
        }

        let viewport_w = ctx.screen_rect().width();

        // Top Header & Live Hardware Telemetry
        egui::TopBottomPanel::top("top_bar")
            .frame(
                egui::Frame::none()
                    .fill(BG_CHROME)
                    .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
                    .inner_margin(egui::Margin::symmetric(16.0, 10.0)),
            )
            .show(ctx, |ui| {
                ui.spacing_mut().item_spacing = Vec2::new(8.0, 6.0);
                // GPU Health Pill data
                let gpu_label = if self.stats.gpu_name.is_empty() {
                    "GPU: Checking...".to_string()
                } else {
                    let mut parts = vec![self.short_gpu_name()];
                    if let Some(t) = self.stats.gpu_temp_c {
                        parts.push(format!("{t}°C"));
                    }
                    match (self.stats.gpu_power_w, self.stats.gpu_power_limit_w) {
                        (Some(d), Some(l)) => parts.push(format!("{d:.1}/{l:.0}W")),
                        (Some(d), None) => parts.push(format!("{d:.1}W")),
                        _ => {}
                    }
                    if let Some(c) = self.stats.gpu_clock_mhz {
                        parts.push(format!("{c} MHz"));
                    }
                    parts.join("  •  ")
                };

                let gpu_color = if self.stats.is_five_watt_locked() {
                    ACCENT_RED
                } else if self.stats.gpu_temp_c.is_some_and(|t| t >= 82) {
                    ACCENT_AMBER
                } else {
                    ACCENT_GREEN
                };
                let gpu_tip = self.gpu_tooltip();

                let ram_label = format!(
                    "CPU {:.0}%  •  RAM {:.1}/{:.1} GB free",
                    self.stats.cpu_usage_pct, self.stats.ram_free_gb, self.stats.ram_total_gb
                );
                let ram_color = if self.stats.ram_free_gb < 3.5 && self.stats.ram_total_gb > 0.0 {
                    ACCENT_AMBER
                } else {
                    ACCENT_SKY
                };

                let ac_info = self.stats.power_online.map(|ac| {
                    if ac {
                        (
                            "AC Plugged In",
                            ACCENT_GREEN,
                            "Running on AC power — full GPU performance available",
                        )
                    } else {
                        (
                            "On Battery!",
                            ACCENT_RED,
                            "Plug in your charger for full GPU clocks",
                        )
                    }
                });

                let app_logo_tex = self.app_logo.clone();
                let brand = |ui: &mut egui::Ui| {
                    if let Some(tex) = &app_logo_tex {
                        ui.add(
                            egui::Image::new(tex)
                                .fit_to_exact_size(Vec2::splat(24.0))
                                .rounding(Rounding::same(6.0)),
                        );
                    } else {
                        let (dot_rect, _) =
                            ui.allocate_exact_size(Vec2::new(10.0, 22.0), egui::Sense::hover());
                        ui.painter()
                            .circle_filled(dot_rect.center(), 4.5, ACCENT_BLUE);
                    }
                    ui.label(
                        RichText::new("GAME HUB")
                            .font(FontId::proportional(18.5))
                            .strong()
                            .color(TEXT_PRIMARY),
                    );
                };

                if viewport_w >= 860.0 {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        brand(ui);
                        ui.add_space(6.0);
                        pill(ui, &gpu_label, gpu_color).on_hover_text(gpu_tip);
                        pill(ui, &ram_label, ram_color);
                        if let Some((ac_text, ac_col, ac_tip)) = ac_info {
                            pill(ui, ac_text, ac_col).on_hover_text(ac_tip);
                        }
                    });
                } else {
                    // Narrow layout: two neat rows so telemetry pills never clip off-screen
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        brand(ui);
                        if let Some((ac_text, ac_col, ac_tip)) = ac_info {
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    pill(ui, ac_text, ac_col).on_hover_text(ac_tip);
                                },
                            );
                        }
                    });
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        let compact_gpu = if viewport_w < 680.0 {
                            self.stats
                                .gpu_temp_c
                                .map(|t| format!("{} • {t}°C", self.short_gpu_name()))
                                .unwrap_or_else(|| self.short_gpu_name())
                        } else {
                            gpu_label.clone()
                        };
                        pill(ui, &compact_gpu, gpu_color).on_hover_text(gpu_tip);
                        pill(ui, &ram_label, ram_color);
                    });
                }

                // Alert Banners
                if self.stats.is_five_watt_locked() {
                    ui.add_space(6.0);
                    alert_banner(
                        ui,
                        "WARNING: GPU Power Limit locked at ~5W / 300MHz (Lenovo EC fail-safe). Shut down -> unplug charger -> hold Power 60s to reset!",
                        Color32::from_rgb(127, 29, 29),
                        Color32::from_rgb(254, 202, 202),
                    );
                } else if self.stats.ram_free_gb < 3.5 && self.stats.ram_total_gb > 0.0 {
                    ui.add_space(6.0);
                    alert_banner(
                        ui,
                        "Low Free RAM (< 3.5 GB) — close Chrome or background apps before launching heavy games.",
                        Color32::from_rgb(120, 53, 15),
                        Color32::from_rgb(253, 230, 138),
                    );
                }
            });

        // Bottom Status Bar
        egui::TopBottomPanel::bottom("status_bar")
            .frame(
                egui::Frame::none()
                    .fill(BG_CHROME)
                    .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
                    .inner_margin(egui::Margin::symmetric(16.0, 7.0)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    let count = self.store.games.len();
                    let running = self.running_ids.len();
                    let left_text = if running > 0 {
                        format!(
                            "{count} games  •  {running} running  •  {}",
                            self.status_msg
                        )
                    } else {
                        format!("{count} games in library  •  {}", self.status_msg)
                    };

                    if viewport_w >= 620.0 {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.label(
                                RichText::new("Auto-GTX 1650  •  Playtime Tracker")
                                    .size(11.5)
                                    .color(TEXT_MUTED),
                            );
                            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(left_text).size(12.0).color(TEXT_SECONDARY),
                                    )
                                    .truncate(),
                                );
                            });
                        });
                    } else {
                        ui.add(
                            egui::Label::new(
                                RichText::new(left_text).size(12.0).color(TEXT_SECONDARY),
                            )
                            .truncate(),
                        );
                    }
                });
            });

        // Main Body
        egui::CentralPanel::default()
            .frame(
                egui::Frame::none()
                    .fill(BG_APP)
                    .inner_margin(egui::Margin::symmetric(16.0, 12.0)),
            )
            .show(ctx, |ui| {
                // Responsive Toolbar
                ui.scope(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(8.0, 8.0);
                    ui.horizontal_wrapped(|ui| {
                        let search_w = (ui.available_width() * 0.19).clamp(135.0, 200.0);
                        let search = egui::TextEdit::singleline(&mut self.search_query)
                            .hint_text("Search games...")
                            .desired_width(search_w)
                            .margin(egui::Margin::symmetric(8.0, 5.0));
                        ui.add(search);

                        for (tab, label) in [
                            (FilterTab::All, "All"),
                            (FilterTab::PcGame, "PC Games"),
                            (FilterTab::Emulator, "Ports"),
                            (FilterTab::Roblox, "Roblox"),
                        ] {
                            let selected = self.filter == tab;
                            let btn = egui::Button::new(
                                RichText::new(label).size(12.5).color(if selected {
                                    Color32::WHITE
                                } else {
                                    TEXT_SECONDARY
                                }),
                            )
                            .fill(if selected { ACCENT_BLUE } else { BG_SURFACE })
                            .stroke(Stroke::new(
                                1.0_f32,
                                if selected {
                                    ACCENT_BLUE
                                } else {
                                    BORDER_SUBTLE
                                },
                            ))
                            .rounding(Rounding::same(14.0))
                            .min_size(Vec2::new(0.0, 26.0));
                            if ui.add(btn).clicked() {
                                self.filter = tab;
                            }
                        }

                        if ui
                            .add(toolbar_button("+ Add Game"))
                            .on_hover_text("Add a game executable manually")
                            .clicked()
                        {
                            self.open_add_dialog();
                        }
                        if ui
                            .add(toolbar_button("Rescan"))
                            .on_hover_text("Scan configured drives for installed games")
                            .clicked()
                        {
                            let before = self.store.games.len();
                            self.store.games =
                                scan_known_games(&self.store.settings.scan_dirs, &self.store.games);
                            let added = self.store.games.len().saturating_sub(before);
                            let _ = save_store(&self.store);
                            self.refresh_gpu_cache();
                            self.set_status(format!("Rescan complete (+{added} new)"));
                        }
                        if ui
                            .add(toolbar_button("Force GPU All"))
                            .on_hover_text("Set GTX 1650 High Performance GPU preference for every game")
                            .clicked()
                        {
                            let mut fixed = 0;
                            for g in &self.store.games {
                                if set_nvidia_forced(&g.exe_path).is_ok() {
                                    fixed += 1;
                                }
                                if let Some(w) = &g.watch_process_name {
                                    let sib = Path::new(&g.working_dir).join(w);
                                    if sib.is_file() {
                                        let _ = set_nvidia_forced(&sib.to_string_lossy());
                                    }
                                }
                            }
                            self.refresh_gpu_cache();
                            self.set_status(format!("Forced GTX 1650 on {fixed} games"));
                        }

                        let has_urgent = self.stats.is_five_watt_locked()
                            || self.stats.power_online == Some(false)
                            || (self.stats.ram_total_gb > 0.0 && self.stats.ram_free_gb < 3.5);
                        let opt_btn = egui::Button::new(
                            RichText::new("Optimizer")
                                .size(12.5)
                                .strong()
                                .color(Color32::WHITE),
                        )
                        .fill(if has_urgent {
                            Color32::from_rgb(185, 28, 28)
                        } else {
                            Color32::from_rgb(79, 70, 229)
                        })
                        .stroke(Stroke::new(
                            1.0_f32,
                            if has_urgent {
                                Color32::from_rgb(239, 68, 68)
                            } else {
                                Color32::from_rgb(99, 102, 241)
                            },
                        ))
                        .rounding(Rounding::same(6.0))
                        .min_size(Vec2::new(0.0, 26.0));
                        if ui
                            .add(opt_btn)
                            .on_hover_text("Open Smart Optimizer & Copy Diagnostics for Antigravity")
                            .clicked()
                        {
                            self.open_optimizer(None);
                        }

                        if ui
                            .checkbox(&mut self.store.settings.auto_force_nvidia, "Auto-force GPU")
                            .changed()
                        {
                            let _ = save_store(&self.store);
                        }
                        if ui
                            .checkbox(
                                &mut self.store.settings.minimize_on_launch,
                                "Minimize on Play",
                            )
                            .changed()
                        {
                            let _ = save_store(&self.store);
                        }
                    });
                });

                ui.add_space(10.0);
                ui.add(egui::Separator::default().spacing(1.0));
                ui.add_space(10.0);

                // Filtered list
                let query = self.search_query.trim().to_lowercase();
                let visible_games: Vec<GameEntry> = self
                    .store
                    .games
                    .iter()
                    .filter(|g| match self.filter {
                        FilterTab::All => true,
                        FilterTab::PcGame => g.category == GameCategory::PcGame,
                        FilterTab::Emulator => g.category == GameCategory::Emulator,
                        FilterTab::Roblox => g.category == GameCategory::Roblox,
                    })
                    .filter(|g| query.is_empty() || g.name.to_lowercase().contains(&query))
                    .cloned()
                    .collect();

                if visible_games.is_empty() {
                    ui.centered_and_justified(|ui| {
                        ui.vertical_centered(|ui| {
                            ui.add_space(40.0);
                            ui.label(
                                RichText::new("No matching games found")
                                    .size(16.0)
                                    .strong()
                                    .color(TEXT_SECONDARY),
                            );
                            ui.add_space(6.0);
                            ui.label(
                                RichText::new("Try clearing your search or click '+ Add Game' / 'Rescan'.")
                                    .size(12.5)
                                    .color(TEXT_MUTED),
                            );
                        });
                    });
                    return;
                }

                // Responsive Game Grid
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.add_space(2.0);
                        let scrollbar_reserve = 14.0;
                        let avail = (ui.available_width() - scrollbar_reserve).max(240.0);
                        let spacing = 14.0;
                        let min_card_w = 264.0;
                        let cols =
                            (((avail + spacing) / (min_card_w + spacing)).floor() as usize).max(1);
                        let card_w = ((avail - spacing * (cols as f32 - 1.0)) / cols as f32)
                            .floor()
                            .max(220.0);

                        for (row_idx, chunk) in visible_games.chunks(cols).enumerate() {
                            if row_idx > 0 {
                                ui.add_space(spacing);
                            }
                            ui.horizontal_top(|ui| {
                                ui.spacing_mut().item_spacing.x = spacing;
                                for game in chunk {
                                    self.render_game_card(ui, ctx, game, card_w);
                                }
                            });
                        }
                        ui.add_space(10.0);
                    });
            });

        self.render_edit_modal(ctx);
        self.render_optimizer_modal(ctx);
    }
}

impl GameManagerApp {
    fn render_game_card(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        game: &GameEntry,
        card_w: f32,
    ) {
        let is_running = self.running_ids.contains(&game.id);
        let gpu_ok = *self.gpu_forced_cache.get(&game.id).unwrap_or(&false);
        let exists = Path::new(&game.exe_path).is_file();
        let cover_tex = self.load_cover_texture(ctx, game);
        let logo = if cover_tex.is_none() {
            self.load_game_logo(ctx, game)
        } else {
            None
        };

        let margin = 11.0_f32;
        let border = 1.0_f32;
        let inner_w = (card_w - margin * 2.0 - border * 2.0).max(160.0);
        let banner_h = (inner_w * 0.38).clamp(100.0, 140.0);

        let card_frame = egui::Frame::none()
            .fill(BG_CARD)
            .stroke(Stroke::new(
                border,
                if is_running { ACCENT_GREEN } else { BORDER_CARD },
            ))
            .rounding(Rounding::same(12.0))
            .inner_margin(egui::Margin::same(margin));

        // Allocate an explicit top-down vertical box so we NEVER inherit the parent row's horizontal layout.
        ui.allocate_ui_with_layout(
            Vec2::new(card_w, 0.0),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                ui.set_width(card_w);
                ui.set_max_width(card_w);

                card_frame.show(ui, |ui| {
                    ui.set_width(inner_w);
                    ui.set_max_width(inner_w);

                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing = Vec2::new(6.0, 0.0);

                        // Cover banner
                        let (banner_rect, _) = ui.allocate_exact_size(
                            Vec2::new(inner_w, banner_h),
                            egui::Sense::hover(),
                        );

                        let mut light_banner = false;
                        if let Some(tex) = cover_tex {
                            let uv = center_crop_uv(tex.size_vec2(), banner_rect.size());
                            egui::Image::new(&tex)
                                .uv(uv)
                                .rounding(Rounding::same(8.0))
                                .paint_at(ui, banner_rect);
                            // Subtle bottom scrim for legibility
                            let scrim = Rect::from_min_max(
                                egui::pos2(banner_rect.left(), banner_rect.bottom() - 36.0),
                                banner_rect.max,
                            );
                            ui.painter().rect_filled(
                                scrim,
                                Rounding {
                                    nw: 0.0,
                                    ne: 0.0,
                                    sw: 8.0,
                                    se: 8.0,
                                },
                                Color32::from_rgba_unmultiplied(0, 0, 0, 120),
                            );
                        } else if let Some(logo) = logo {
                            light_banner = logo.is_light_bg;
                            let bg = logo.tint.unwrap_or_else(|| banner_color(&game.name));
                            ui.painter()
                                .rect_filled(banner_rect, Rounding::same(8.0), bg);

                            // Soft bottom scrim for crisp category contrast
                            let scrim = Rect::from_min_max(
                                egui::pos2(banner_rect.left(), banner_rect.bottom() - 30.0),
                                banner_rect.max,
                            );
                            ui.painter().rect_filled(
                                scrim,
                                Rounding {
                                    nw: 0.0,
                                    ne: 0.0,
                                    sw: 8.0,
                                    se: 8.0,
                                },
                                if light_banner {
                                    Color32::from_rgba_unmultiplied(15, 23, 42, 34)
                                } else {
                                    Color32::from_rgba_unmultiplied(0, 0, 0, 88)
                                },
                            );

                            // Subtle inner sheen border
                            ui.painter().rect_stroke(
                                banner_rect.shrink(0.5),
                                Rounding::same(8.0),
                                Stroke::new(
                                    1.0_f32,
                                    if light_banner {
                                        Color32::from_rgba_unmultiplied(255, 255, 255, 90)
                                    } else {
                                        Color32::from_rgba_unmultiplied(255, 255, 255, 28)
                                    },
                                ),
                            );

                            // Preserve exact icon aspect ratio; cap small icons so they stay crisp
                            let max_logo_dim = if logo.width.max(logo.height) <= 48 {
                                60.0
                            } else {
                                (banner_rect.height() - 28.0).clamp(64.0, 92.0)
                            };
                            let nat_w = logo.width.max(1) as f32;
                            let nat_h = logo.height.max(1) as f32;
                            let scale = (max_logo_dim / nat_w).min(max_logo_dim / nat_h);
                            let draw_size = Vec2::new(nat_w * scale, nat_h * scale);
                            let center = banner_rect.center() - Vec2::new(0.0, 6.0);
                            let icon_rect = Rect::from_center_size(center, draw_size);

                            // Subtle soft backing shadow behind non-monochrome icons
                            if !light_banner {
                                ui.painter().rect_filled(
                                    icon_rect.expand(4.0),
                                    Rounding::same(12.0),
                                    Color32::from_rgba_unmultiplied(0, 0, 0, 48),
                                );
                            }

                            egui::Image::new(&logo.tex)
                                .rounding(Rounding::same(8.0))
                                .paint_at(ui, icon_rect);
                        } else {
                            let base = banner_color(&game.name);
                            ui.painter()
                                .rect_filled(banner_rect, Rounding::same(8.0), base);
                            // Soft bottom scrim for crisp category contrast (no harsh mid seam)
                            let scrim = Rect::from_min_max(
                                egui::pos2(banner_rect.left(), banner_rect.bottom() - 30.0),
                                banner_rect.max,
                            );
                            ui.painter().rect_filled(
                                scrim,
                                Rounding {
                                    nw: 0.0,
                                    ne: 0.0,
                                    sw: 8.0,
                                    se: 8.0,
                                },
                                Color32::from_rgba_unmultiplied(0, 0, 0, 72),
                            );
                            // Subtle inner sheen border
                            ui.painter().rect_stroke(
                                banner_rect.shrink(0.5),
                                Rounding::same(8.0),
                                Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(255, 255, 255, 26)),
                            );
                            let initials: String = game
                                .name
                                .split_whitespace()
                                .take(3)
                                .filter_map(|w| w.chars().next())
                                .collect::<String>()
                                .to_uppercase();
                            ui.painter().text(
                                banner_rect.center() - Vec2::new(0.0, 6.0),
                                egui::Align2::CENTER_CENTER,
                                initials,
                                FontId::proportional(34.0),
                                Color32::from_rgba_unmultiplied(255, 255, 255, 235),
                            );
                        }

                        // Category label pinned bottom-left inside banner
                        ui.painter().text(
                            banner_rect.left_bottom() + Vec2::new(10.0, -8.0),
                            egui::Align2::LEFT_BOTTOM,
                            game.category.label(),
                            FontId::proportional(11.0),
                            if light_banner {
                                Color32::from_rgba_unmultiplied(15, 23, 42, 225)
                            } else {
                                Color32::from_rgba_unmultiplied(241, 245, 249, 220)
                            },
                        );

                        // Running indicator pinned top-right inside banner
                        if is_running {
                            let badge_rect = Rect::from_min_size(
                                egui::pos2(banner_rect.right() - 78.0, banner_rect.top() + 8.0),
                                Vec2::new(70.0, 20.0),
                            );
                            ui.painter().rect_filled(
                                badge_rect,
                                Rounding::same(10.0),
                                Color32::from_rgba_unmultiplied(21, 128, 61, 235),
                            );
                            ui.painter().text(
                                badge_rect.center(),
                                egui::Align2::CENTER_CENTER,
                                "● LIVE",
                                FontId::proportional(10.5),
                                Color32::WHITE,
                            );
                        }

                        ui.add_space(10.0);

                        // Game title (single-line truncated with tooltip)
                        ui.add(
                            egui::Label::new(
                                RichText::new(&game.name)
                                    .size(15.5)
                                    .strong()
                                    .color(TEXT_PRIMARY),
                            )
                            .truncate(),
                        )
                        .on_hover_text(format!("{}\n{}", game.name, game.exe_path));

                        ui.add_space(4.0);

                        // Playtime / Runs metadata
                        ui.add(
                            egui::Label::new(
                                RichText::new(format!(
                                    "Played: {}  •  Runs: {}",
                                    format_playtime(game.playtime_seconds),
                                    game.launch_count
                                ))
                                .size(11.5)
                                .color(TEXT_SECONDARY),
                            )
                            .truncate(),
                        );

                        ui.add_space(8.0);

                        // Status / GPU badge row (fixed height for clean row alignment)
                        ui.allocate_ui_with_layout(
                            Vec2::new(inner_w, 22.0),
                            egui::Layout::left_to_right(egui::Align::Center),
                            |ui| {
                                ui.spacing_mut().item_spacing.x = 6.0;
                                if gpu_ok {
                                    small_badge(
                                        ui,
                                        "GTX 1650 Forced",
                                        Color32::from_rgb(22, 101, 52),
                                    );
                                } else {
                                    let force_btn = egui::Button::new(
                                        RichText::new("Force GTX 1650")
                                            .size(11.0)
                                            .color(Color32::WHITE),
                                    )
                                    .fill(Color32::from_rgb(146, 64, 14))
                                    .rounding(Rounding::same(6.0))
                                    .min_size(Vec2::new(0.0, 20.0));
                                    if ui
                                        .add(force_btn)
                                        .on_hover_text(
                                            "Set Windows High Performance GPU preference",
                                        )
                                        .clicked()
                                        && set_nvidia_forced(&game.exe_path).is_ok()
                                    {
                                        self.gpu_forced_cache.insert(game.id.clone(), true);
                                        self.set_status(format!(
                                            "Forced GTX 1650 for {}",
                                            game.name
                                        ));
                                    }
                                }
                                if !exists {
                                    small_badge(
                                        ui,
                                        "EXE Missing",
                                        Color32::from_rgb(153, 27, 27),
                                    );
                                }
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        let opt_pill = egui::Button::new(
                                            RichText::new("Optimize")
                                                .size(10.8)
                                                .color(Color32::from_rgb(199, 210, 254)),
                                        )
                                        .fill(Color32::from_rgb(38, 35, 82))
                                        .stroke(Stroke::new(
                                            1.0_f32,
                                            Color32::from_rgb(79, 70, 229),
                                        ))
                                        .rounding(Rounding::same(6.0))
                                        .min_size(Vec2::new(0.0, 20.0));
                                        if ui
                                            .add(opt_pill)
                                            .on_hover_text(
                                                "Check performance issues & fixes for this game",
                                            )
                                            .clicked()
                                        {
                                            self.open_optimizer(Some(&game.id));
                                        }
                                    },
                                );
                            },
                        );

                        ui.add_space(10.0);

                        // Primary Play button (exact card inner width)
                        let play_btn = egui::Button::new(
                            RichText::new(if is_running { "● RUNNING" } else { "▶ PLAY" })
                                .size(13.5)
                                .strong()
                                .color(Color32::WHITE),
                        )
                        .fill(if is_running {
                            Color32::from_rgb(21, 128, 61)
                        } else if exists {
                            ACCENT_BLUE
                        } else {
                            Color32::from_rgb(63, 73, 91)
                        })
                        .min_size(Vec2::new(inner_w, 36.0))
                        .rounding(Rounding::same(8.0));

                        if ui.add_enabled(exists && !is_running, play_btn).clicked() {
                            self.launch(ctx, &game.id);
                        }

                        ui.add_space(8.0);

                        // Secondary actions: clean 3x2 uniform grid (no vertical character wrapping!)
                        let btn_gap = 6.0_f32;
                        let btn_w = ((inner_w - btn_gap * 2.0) / 3.0).floor().max(52.0);
                        let btn_h = 26.0_f32;
                        let has_cfg = game.config_path.is_some();

                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = btn_gap;
                            let cfg_btn = card_action_button("Config", btn_w, btn_h, false);
                            let resp = ui.add_enabled(has_cfg, cfg_btn).on_hover_text(if has_cfg {
                                "Open config / log file"
                            } else {
                                "No config file set — click Edit to add"
                            });
                            if resp.clicked() {
                                if let Some(cfg) = &game.config_path {
                                    open_file_default(cfg);
                                }
                            }

                            if ui
                                .add(card_action_button("Folder", btn_w, btn_h, false))
                                .on_hover_text("Open game folder in Explorer")
                                .clicked()
                            {
                                open_path(&game.working_dir);
                            }

                            if ui
                                .add(card_action_button("Cover", btn_w, btn_h, false))
                                .on_hover_text("Choose a custom cover image")
                                .clicked()
                            {
                                if let Some(img) = rfd::FileDialog::new()
                                    .add_filter("Image", &["png", "jpg", "jpeg", "bmp", "ico"])
                                    .set_title("Choose Cover Image")
                                    .pick_file()
                                {
                                    if let Some(g) =
                                        self.store.games.iter_mut().find(|x| x.id == game.id)
                                    {
                                        g.cover_path = Some(img.to_string_lossy().to_string());
                                    }
                                    self.cover_textures.remove(&game.id);
                                    let _ = save_store(&self.store);
                                    self.set_status(format!("Updated cover for {}", game.name));
                                }
                            }
                        });

                        ui.add_space(btn_gap);

                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = btn_gap;
                            if ui
                                .add(card_action_button("Shortcut", btn_w, btn_h, false))
                                .on_hover_text("Create a Desktop shortcut")
                                .clicked()
                            {
                                match create_desktop_shortcut(
                                    &game.name,
                                    &game.exe_path,
                                    &game.working_dir,
                                ) {
                                    Ok(()) => self.set_status(format!(
                                        "Desktop shortcut created for {}",
                                        game.name
                                    )),
                                    Err(e) => self.set_status(format!("Shortcut error: {e}")),
                                }
                            }

                            if ui
                                .add(card_action_button("Edit", btn_w, btn_h, false))
                                .on_hover_text("Edit game name, executable, args, or config")
                                .clicked()
                            {
                                self.edit_modal = Some(EditModal {
                                    editing_id: Some(game.id.clone()),
                                    name: game.name.clone(),
                                    exe_path: game.exe_path.clone(),
                                    working_dir: game.working_dir.clone(),
                                    args: game.args.clone(),
                                    config_path: game.config_path.clone().unwrap_or_default(),
                                    category: game.category.clone(),
                                });
                            }

                            if ui
                                .add(card_action_button("Remove", btn_w, btn_h, true))
                                .on_hover_text("Remove from library (does not delete game files)")
                                .clicked()
                            {
                                self.store.games.retain(|g| g.id != game.id);
                                let _ = save_store(&self.store);
                                self.set_status(format!("Removed {} from library", game.name));
                            }
                        });
                    });
                });
            },
        );
    }

    fn render_edit_modal(&mut self, ctx: &egui::Context) {
        let Some(mut modal) = self.edit_modal.take() else {
            return;
        };
        let mut keep_open = true;
        let mut save_clicked = false;

        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            keep_open = false;
        }

        let modal_w = (ctx.screen_rect().width() - 40.0).clamp(300.0, 460.0);
        let label_w = 92.0;
        let input_w = (modal_w - label_w - 40.0).max(160.0);

        egui::Window::new(if modal.editing_id.is_some() {
            "Edit Game"
        } else {
            "Add Game"
        })
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
        .fixed_size(Vec2::new(modal_w, 0.0))
        .show(ctx, |ui| {
            ui.set_width(modal_w - 20.0);
            egui::Grid::new("edit_grid")
                .num_columns(2)
                .spacing([10.0, 8.0])
                .show(ui, |ui| {
                    ui.label("Name:");
                    ui.add_sized(
                        [input_w, 24.0],
                        egui::TextEdit::singleline(&mut modal.name),
                    );
                    ui.end_row();

                    ui.label("Executable:");
                    ui.horizontal(|ui| {
                        ui.add_sized(
                            [(input_w - 38.0).max(100.0), 24.0],
                            egui::TextEdit::singleline(&mut modal.exe_path),
                        );
                        if ui.button("...").on_hover_text("Browse .exe").clicked() {
                            if let Some(f) = rfd::FileDialog::new()
                                .add_filter("Executable", &["exe"])
                                .pick_file()
                            {
                                modal.exe_path = f.to_string_lossy().to_string();
                                if modal.working_dir.trim().is_empty() {
                                    modal.working_dir = f
                                        .parent()
                                        .map(|p| p.to_string_lossy().to_string())
                                        .unwrap_or_default();
                                }
                            }
                        }
                    });
                    ui.end_row();

                    ui.label("Working Dir:");
                    ui.add_sized(
                        [input_w, 24.0],
                        egui::TextEdit::singleline(&mut modal.working_dir),
                    );
                    ui.end_row();

                    ui.label("Launch Args:");
                    ui.add_sized(
                        [input_w, 24.0],
                        egui::TextEdit::singleline(&mut modal.args),
                    );
                    ui.end_row();

                    ui.label("Config / Log:");
                    ui.horizontal(|ui| {
                        ui.add_sized(
                            [(input_w - 38.0).max(100.0), 24.0],
                            egui::TextEdit::singleline(&mut modal.config_path),
                        );
                        if ui.button("...").on_hover_text("Browse config/log").clicked() {
                            if let Some(f) = rfd::FileDialog::new().pick_file() {
                                modal.config_path = f.to_string_lossy().to_string();
                            }
                        }
                    });
                    ui.end_row();

                    ui.label("Category:");
                    ui.horizontal_wrapped(|ui| {
                        ui.selectable_value(&mut modal.category, GameCategory::PcGame, "PC Game");
                        ui.selectable_value(&mut modal.category, GameCategory::Emulator, "Port");
                        ui.selectable_value(&mut modal.category, GameCategory::Roblox, "Roblox");
                        ui.selectable_value(&mut modal.category, GameCategory::Other, "Other");
                    });
                    ui.end_row();
                });

            ui.add_space(12.0);
            ui.horizontal(|ui| {
                let save_btn = egui::Button::new(RichText::new("Save").strong().color(Color32::WHITE))
                    .fill(ACCENT_BLUE)
                    .min_size(Vec2::new(76.0, 28.0))
                    .rounding(Rounding::same(6.0));
                if ui.add(save_btn).clicked() {
                    save_clicked = true;
                    keep_open = false;
                }
                let cancel_btn = egui::Button::new("Cancel")
                    .min_size(Vec2::new(76.0, 28.0))
                    .rounding(Rounding::same(6.0));
                if ui.add(cancel_btn).clicked() {
                    keep_open = false;
                }
            });
        });

        if save_clicked && !modal.name.trim().is_empty() && !modal.exe_path.trim().is_empty() {
            let cfg = if modal.config_path.trim().is_empty() {
                None
            } else {
                Some(modal.config_path.trim().to_string())
            };

            if let Some(id) = &modal.editing_id {
                if let Some(g) = self.store.games.iter_mut().find(|x| &x.id == id) {
                    g.name = modal.name.trim().to_string();
                    g.exe_path = modal.exe_path.trim().to_string();
                    g.working_dir = modal.working_dir.trim().to_string();
                    g.args = modal.args.trim().to_string();
                    g.config_path = cfg;
                    g.category = modal.category.clone();
                }
                self.logo_textures.remove(id);
                self.set_status(format!("Updated {}", modal.name));
            } else {
                let id = format!("custom_{}", now_unix_secs());
                if self.store.settings.auto_force_nvidia {
                    let _ = set_nvidia_forced(modal.exe_path.trim());
                }
                self.store.games.push(GameEntry {
                    id,
                    name: modal.name.trim().to_string(),
                    exe_path: modal.exe_path.trim().to_string(),
                    working_dir: modal.working_dir.trim().to_string(),
                    args: modal.args.trim().to_string(),
                    category: modal.category.clone(),
                    config_path: cfg,
                    cover_path: None,
                    watch_process_name: None,
                    playtime_seconds: 0,
                    last_played_ts: None,
                    launch_count: 0,
                });
                self.set_status(format!("Added {}", modal.name));
            }
            let _ = save_store(&self.store);
            self.refresh_gpu_cache();
        }

        if keep_open {
            self.edit_modal = Some(modal);
        }
    }

    fn render_optimizer_modal(&mut self, ctx: &egui::Context) {
        let Some(report) = self.optimizer_report.take() else {
            return;
        };

        let mut keep_open = true;
        let mut rescan_requested = false;
        let mut pending_fix: Option<FixAction> = None;
        let mut copy_requested = false;

        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            keep_open = false;
        }

        let screen = ctx.screen_rect();
        let modal_w = (screen.width() - 40.0).clamp(360.0, 660.0);
        let max_scroll_h = (screen.height() - 210.0).clamp(260.0, 460.0);
        let row_w = (modal_w - 36.0).max(260.0);

        // Soft dimmed backdrop so the optimizer panel stands out cleanly above the grid
        egui::Area::new(egui::Id::new("optimizer_backdrop"))
            .fixed_pos(screen.min)
            .order(egui::Order::Middle)
            .interactable(true)
            .show(ctx, |ui| {
                let (rect, resp) = ui.allocate_exact_size(screen.size(), egui::Sense::click());
                ui.painter()
                    .rect_filled(rect, Rounding::ZERO, Color32::from_rgba_unmultiplied(5, 8, 14, 165));
                if resp.clicked() {
                    keep_open = false;
                }
            });

        let title = if let Some(fid) = &report.focus_game_id {
            let name = self
                .store
                .games
                .iter()
                .find(|g| &g.id == fid)
                .map(|g| g.name.as_str())
                .unwrap_or("Game");
            format!("Smart Optimizer — {name}")
        } else {
            "Smart Optimizer — PC & Games".to_string()
        };

        let score_color = if report.score >= 85 {
            ACCENT_GREEN
        } else if report.score >= 60 {
            ACCENT_AMBER
        } else {
            ACCENT_RED
        };

        egui::Window::new(title)
            .collapsible(false)
            .resizable(false)
            .order(egui::Order::Foreground)
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .fixed_size(Vec2::new(modal_w, 0.0))
            .show(ctx, |ui| {
                ui.set_width(modal_w - 20.0);

                // Top Summary Bar: Score + Action buttons
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(8.0, 6.0);
                    egui::Frame::none()
                        .fill(Color32::from_rgb(24, 31, 46))
                        .stroke(Stroke::new(1.0_f32, score_color))
                        .rounding(Rounding::same(8.0))
                        .inner_margin(egui::Margin::symmetric(10.0, 5.0))
                        .show(ui, |ui| {
                            ui.label(
                                RichText::new(format!("Health: {}/100", report.score))
                                    .size(13.0)
                                    .strong()
                                    .color(score_color),
                            );
                        });

                    if ui.add(toolbar_button("Re-scan")).clicked() {
                        rescan_requested = true;
                    }

                    let copy_btn = egui::Button::new(
                        RichText::new("Copy for Antigravity")
                            .size(12.2)
                            .strong()
                            .color(Color32::WHITE),
                    )
                    .fill(ACCENT_BLUE)
                    .rounding(Rounding::same(6.0))
                    .min_size(Vec2::new(0.0, 26.0));
                    if ui
                        .add(copy_btn)
                        .on_hover_text(
                            "Copies live telemetry & findings — paste directly into Antigravity chat for deeper tuning",
                        )
                        .clicked()
                    {
                        copy_requested = true;
                    }

                    if report.focus_game_id.is_some()
                        && ui.add(toolbar_button("Show All Games")).clicked()
                    {
                        // Re-scan across all games
                        self.optimizer_report =
                            Some(run_diagnostics(&self.store, &self.stats, None));
                        return;
                    }
                });

                ui.add_space(8.0);
                ui.add(egui::Separator::default().spacing(1.0));
                ui.add_space(8.0);

                egui::ScrollArea::vertical()
                    .max_height(max_scroll_h)
                    .min_scrolled_height(max_scroll_h.min(360.0))
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.set_width(row_w);
                        // Section 1: PC Health
                        ui.label(
                            RichText::new("PC HEALTH")
                                .size(11.0)
                                .strong()
                                .color(TEXT_MUTED),
                        );
                        ui.add_space(4.0);
                        for f in &report.pc_findings {
                            if let Some(act) = render_finding_row(ui, f, row_w) {
                                pending_fix = Some(act);
                            }
                            ui.add_space(5.0);
                        }

                        // Section 2: Game Checks
                        for (_gid, gname, findings) in &report.game_findings {
                            ui.add_space(8.0);
                            ui.label(
                                RichText::new(gname.to_uppercase())
                                    .size(11.0)
                                    .strong()
                                    .color(TEXT_MUTED),
                            );
                            ui.add_space(4.0);
                            for f in findings {
                                if let Some(act) = render_finding_row(ui, f, row_w) {
                                    pending_fix = Some(act);
                                }
                                ui.add_space(5.0);
                            }
                        }

                        // Section 3: Background RAM Apps
                        if !report.top_ram_apps.is_empty() {
                            ui.add_space(8.0);
                            ui.label(
                                RichText::new("BACKGROUND APPS USING RAM")
                                    .size(11.0)
                                    .strong()
                                    .color(TEXT_MUTED),
                            );
                            ui.add_space(4.0);
                            for app in &report.top_ram_apps {
                                egui::Frame::none()
                                    .fill(BG_SURFACE)
                                    .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
                                    .rounding(Rounding::same(7.0))
                                    .inner_margin(egui::Margin::symmetric(10.0, 6.0))
                                    .show(ui, |ui| {
                                        ui.set_width((row_w - 22.0).max(180.0));
                                        ui.horizontal(|ui| {
                                            ui.label(
                                                RichText::new(&app.name)
                                                    .size(12.2)
                                                    .color(TEXT_PRIMARY),
                                            );
                                            ui.label(
                                                RichText::new(format!("{} MB", app.ram_mb))
                                                    .size(11.5)
                                                    .color(ACCENT_AMBER),
                                            );
                                            ui.with_layout(
                                                egui::Layout::right_to_left(egui::Align::Center),
                                                |ui| {
                                                    let close_btn = egui::Button::new(
                                                        RichText::new("Close")
                                                            .size(11.0)
                                                            .color(Color32::from_rgb(248, 113, 113)),
                                                    )
                                                    .fill(Color32::from_rgb(38, 26, 32))
                                                    .stroke(Stroke::new(
                                                        1.0_f32,
                                                        Color32::from_rgb(90, 42, 48),
                                                    ))
                                                    .rounding(Rounding::same(5.0))
                                                    .min_size(Vec2::new(54.0, 22.0));
                                                    if ui
                                                        .add(close_btn)
                                                        .on_hover_text(format!(
                                                            "Close {} (PID {}) to free RAM",
                                                            app.name, app.pid
                                                        ))
                                                        .clicked()
                                                    {
                                                        pending_fix = Some(FixAction::KillProcess {
                                                            pid: app.pid,
                                                            name: app.name.clone(),
                                                        });
                                                    }
                                                },
                                            );
                                        });
                                    });
                                ui.add_space(5.0);
                            }
                        }
                    });

                ui.add_space(8.0);
                ui.add(egui::Separator::default().spacing(1.0));
                ui.add_space(8.0);

                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("Tip: Paste the copied diagnostics into Antigravity for custom tuning.")
                            .size(11.0)
                            .color(TEXT_MUTED),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let done_btn = egui::Button::new("Close")
                            .min_size(Vec2::new(72.0, 26.0))
                            .rounding(Rounding::same(6.0));
                        if ui.add(done_btn).clicked() {
                            keep_open = false;
                        }
                    });
                });
            });

        if copy_requested {
            let prompt = build_antigravity_prompt(&report, &self.store, &self.stats);
            ctx.copy_text(prompt);
            self.set_status("Copied diagnostics snapshot — paste it into Antigravity!");
        }

        if let Some(action) = pending_fix {
            match apply_fix(&action) {
                Ok(msg) => {
                    self.set_status(msg);
                    self.refresh_gpu_cache();
                }
                Err(e) => self.set_status(format!("Fix failed: {e}")),
            }
            rescan_requested = true;
        }

        if self.optimizer_report.is_some() {
            return; // "Show All Games" already populated a fresh report
        }

        if keep_open {
            if rescan_requested {
                self.optimizer_report = Some(run_diagnostics(
                    &self.store,
                    &self.stats,
                    report.focus_game_id.as_deref(),
                ));
            } else {
                self.optimizer_report = Some(report);
            }
        }
    }
}

fn render_finding_row(ui: &mut egui::Ui, f: &Finding, row_w: f32) -> Option<FixAction> {
    let mut clicked_fix = None;
    let dot_color = match f.severity {
        Severity::Ok => ACCENT_GREEN,
        Severity::Warn => ACCENT_AMBER,
        Severity::Critical => ACCENT_RED,
    };
    let inner_w = (row_w - 22.0).max(180.0);

    egui::Frame::none()
        .fill(BG_SURFACE)
        .stroke(Stroke::new(
            1.0_f32,
            match f.severity {
                Severity::Critical => Color32::from_rgb(127, 29, 29),
                Severity::Warn => Color32::from_rgb(113, 63, 18),
                Severity::Ok => BORDER_SUBTLE,
            },
        ))
        .rounding(Rounding::same(7.0))
        .inner_margin(egui::Margin::symmetric(10.0, 7.0))
        .show(ui, |ui| {
            ui.set_width(inner_w);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                let (dot_rect, _) =
                    ui.allocate_exact_size(Vec2::new(8.0, 20.0), egui::Sense::hover());
                ui.painter()
                    .circle_filled(dot_rect.center(), 4.0, dot_color);

                let text_w = if f.fix.is_some() {
                    (inner_w - 134.0).max(120.0)
                } else {
                    (inner_w - 20.0).max(140.0)
                };

                ui.allocate_ui_with_layout(
                    Vec2::new(text_w, 0.0),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        ui.label(
                            RichText::new(&f.title)
                                .size(12.2)
                                .strong()
                                .color(TEXT_PRIMARY),
                        );
                        ui.label(
                            RichText::new(&f.detail)
                                .size(11.0)
                                .color(TEXT_SECONDARY),
                        );
                    },
                );

                if let (Some(action), Some(label)) = (&f.fix, &f.fix_label) {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let btn = egui::Button::new(
                            RichText::new(label).size(11.0).strong().color(Color32::WHITE),
                        )
                        .fill(if f.severity == Severity::Ok {
                            Color32::from_rgb(41, 52, 74)
                        } else {
                            ACCENT_BLUE
                        })
                        .rounding(Rounding::same(5.0))
                        .min_size(Vec2::new(86.0, 24.0));
                        if ui.add(btn).clicked() {
                            clicked_fix = Some(action.clone());
                        }
                    });
                }
            });
        });

    clicked_fix
}

fn apply_dark_theme(ctx: &egui::Context) {
    let mut visuals = egui::Visuals::dark();
    visuals.window_fill = Color32::from_rgb(18, 23, 33);
    visuals.window_rounding = Rounding::same(10.0);
    visuals.window_stroke = Stroke::new(1.0_f32, BORDER_CARD);
    visuals.panel_fill = BG_APP;
    visuals.widgets.noninteractive.bg_fill = BG_CARD;
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, TEXT_SECONDARY);
    visuals.widgets.inactive.bg_fill = BG_SURFACE;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, BORDER_SUBTLE);
    visuals.widgets.inactive.rounding = Rounding::same(6.0);
    visuals.widgets.hovered.bg_fill = Color32::from_rgb(41, 52, 74);
    visuals.widgets.hovered.rounding = Rounding::same(6.0);
    visuals.widgets.active.bg_fill = ACCENT_BLUE;
    visuals.widgets.active.rounding = Rounding::same(6.0);
    visuals.selection.bg_fill = ACCENT_BLUE;
    visuals.extreme_bg_color = Color32::from_rgb(14, 18, 26);
    ctx.set_visuals(visuals);

    let mut style = (*ctx.style()).clone();
    style.spacing.button_padding = Vec2::new(10.0, 5.0);
    style.spacing.interact_size.y = 24.0;
    ctx.set_style(style);
}

fn toolbar_button(label: &str) -> egui::Button<'_> {
    egui::Button::new(RichText::new(label).size(12.5).color(TEXT_PRIMARY))
        .fill(BG_SURFACE)
        .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
        .rounding(Rounding::same(6.0))
        .min_size(Vec2::new(0.0, 26.0))
}

fn card_action_button(label: &str, width: f32, height: f32, danger: bool) -> egui::Button<'_> {
    let fg = if danger {
        Color32::from_rgb(248, 113, 113)
    } else {
        Color32::from_rgb(203, 213, 225)
    };
    egui::Button::new(RichText::new(label).size(11.5).color(fg))
        .fill(BG_SURFACE)
        .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
        .rounding(Rounding::same(6.0))
        .min_size(Vec2::new(width, height))
}

fn pill(ui: &mut egui::Ui, text: &str, dot_color: Color32) -> egui::Response {
    egui::Frame::none()
        .fill(Color32::from_rgb(23, 29, 41))
        .stroke(Stroke::new(1.0_f32, Color32::from_rgb(40, 50, 68)))
        .rounding(Rounding::same(16.0))
        .inner_margin(egui::Margin::symmetric(10.0, 4.0))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                let (rect, _) = ui.allocate_exact_size(Vec2::splat(8.0), egui::Sense::hover());
                ui.painter().circle_filled(rect.center(), 4.0, dot_color);
                ui.label(
                    RichText::new(text)
                        .size(11.8)
                        .color(Color32::from_rgb(226, 232, 240)),
                );
            });
        })
        .response
}

fn small_badge(ui: &mut egui::Ui, text: &str, bg: Color32) {
    egui::Frame::none()
        .fill(bg)
        .rounding(Rounding::same(6.0))
        .inner_margin(egui::Margin::symmetric(7.0, 2.0))
        .show(ui, |ui| {
            ui.label(RichText::new(text).size(11.0).color(Color32::WHITE));
        });
}

fn alert_banner(ui: &mut egui::Ui, text: &str, bg: Color32, fg: Color32) {
    egui::Frame::none()
        .fill(bg)
        .rounding(Rounding::same(8.0))
        .inner_margin(egui::Margin::symmetric(12.0, 6.0))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new(text).size(12.0).strong().color(fg));
        });
}

fn center_crop_uv(img_size: Vec2, target_size: Vec2) -> Rect {
    if img_size.x <= 0.0 || img_size.y <= 0.0 || target_size.x <= 0.0 || target_size.y <= 0.0 {
        return Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
    }
    let img_aspect = img_size.x / img_size.y;
    let target_aspect = target_size.x / target_size.y;
    if img_aspect > target_aspect {
        let frac = target_aspect / img_aspect;
        let pad = (1.0 - frac) * 0.5;
        Rect::from_min_max(egui::pos2(pad, 0.0), egui::pos2(1.0 - pad, 1.0))
    } else {
        let frac = img_aspect / target_aspect;
        let pad = (1.0 - frac) * 0.5;
        Rect::from_min_max(egui::pos2(0.0, pad), egui::pos2(1.0, 1.0 - pad))
    }
}

fn banner_color(name: &str) -> Color32 {
    let palette = [
        Color32::from_rgb(24, 52, 122),
        Color32::from_rgb(76, 29, 125),
        Color32::from_rgb(13, 108, 100),
        Color32::from_rgb(136, 27, 36),
        Color32::from_rgb(44, 58, 82),
        Color32::from_rgb(58, 52, 174),
    ];
    let hash: usize = name.bytes().map(|b| b as usize).sum();
    palette[hash % palette.len()]
}
