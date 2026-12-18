use crate::models::{GameCategory, GameEntry, HardwareStats, LibraryStore};
use crate::system_ops::{
    create_desktop_shortcut, format_playtime, is_nvidia_forced, launch_and_track, load_store,
    now_unix_secs, open_file_default, open_path, poll_hardware_stats, save_store, scan_known_games,
    set_nvidia_forced,
};
use eframe::egui::{
    self, Color32, ColorImage, FontId, RichText, Rounding, Stroke, TextureHandle, TextureOptions,
    Vec2,
};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};
use sysinfo::System;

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

pub struct GameManagerApp {
    store: LibraryStore,
    stats: HardwareStats,
    rx_stats: Receiver<HardwareStats>,
    rx_game_done: Receiver<(String, u64)>,
    tx_game_done: Sender<(String, u64)>,
    running_ids: HashSet<String>,
    gpu_forced_cache: HashMap<String, bool>,
    cover_textures: HashMap<String, Option<TextureHandle>>,
    search_query: String,
    filter: FilterTab,
    status_msg: String,
    status_time: Instant,
    edit_modal: Option<EditModal>,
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

        let mut app = Self {
            store,
            stats: HardwareStats::default(),
            rx_stats,
            rx_game_done,
            tx_game_done,
            running_ids: HashSet::new(),
            gpu_forced_cache: HashMap::new(),
            cover_textures: HashMap::new(),
            search_query: String::new(),
            filter: FilterTab::All,
            status_msg: "Ready".to_string(),
            status_time: Instant::now(),
            edit_modal: None,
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
}

impl eframe::App for GameManagerApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        while let Ok(s) = self.rx_stats.try_recv() {
            self.stats = s;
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

        // Top Header & Live Hardware Telemetry
        egui::TopBottomPanel::top("top_bar")
            .frame(
                egui::Frame::none()
                    .fill(Color32::from_rgb(14, 17, 24))
                    .inner_margin(egui::Margin::symmetric(18.0, 12.0)),
            )
            .show(ctx, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        RichText::new("GAME HUB")
                            .font(FontId::proportional(20.0))
                            .strong()
                            .color(Color32::from_rgb(240, 246, 255)),
                    );
                    ui.add_space(12.0);

                    // GPU Health Pill
                    let gpu_label = if self.stats.gpu_name.is_empty() {
                        "GPU: Checking...".to_string()
                    } else {
                        let temp = self
                            .stats
                            .gpu_temp_c
                            .map(|t| format!("{t}°C"))
                            .unwrap_or_else(|| "--".into());
                        let pwr = match (self.stats.gpu_power_w, self.stats.gpu_power_limit_w) {
                            (Some(d), Some(l)) => format!("{d:.1}W / {l:.0}W"),
                            (Some(d), None) => format!("{d:.1}W"),
                            _ => "--".into(),
                        };
                        let clk = self
                            .stats
                            .gpu_clock_mhz
                            .map(|c| format!("{c} MHz"))
                            .unwrap_or_default();
                        format!("{}  |  {}  |  {}  |  {}", self.stats.gpu_name, temp, pwr, clk)
                    };

                    let gpu_color = if self.stats.is_five_watt_locked() {
                        Color32::from_rgb(239, 68, 68)
                    } else if self.stats.gpu_temp_c.is_some_and(|t| t >= 82) {
                        Color32::from_rgb(245, 158, 11)
                    } else {
                        Color32::from_rgb(34, 197, 94)
                    };

                    pill(ui, &gpu_label, gpu_color);

                    let ram_color = if self.stats.ram_free_gb < 3.5 && self.stats.ram_total_gb > 0.0
                    {
                        Color32::from_rgb(245, 158, 11)
                    } else {
                        Color32::from_rgb(56, 189, 248)
                    };
                    pill(
                        ui,
                        &format!(
                            "CPU: {:.0}%  |  Free RAM: {:.1} / {:.1} GB",
                            self.stats.cpu_usage_pct, self.stats.ram_free_gb, self.stats.ram_total_gb
                        ),
                        ram_color,
                    );

                    if let Some(ac) = self.stats.power_online {
                        let (ac_text, ac_col) = if ac {
                            ("AC Plugged In", Color32::from_rgb(34, 197, 94))
                        } else {
                            ("On Battery (Plug In!)", Color32::from_rgb(239, 68, 68))
                        };
                        pill(ui, ac_text, ac_col);
                    }
                });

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
                    .fill(Color32::from_rgb(14, 17, 24))
                    .inner_margin(egui::Margin::symmetric(18.0, 8.0)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    let count = self.store.games.len();
                    ui.label(
                        RichText::new(format!("{count} games in library  •  {}", self.status_msg))
                            .size(12.0)
                            .color(Color32::from_rgb(148, 163, 184)),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(
                            RichText::new("Auto-GTX 1650 + Playtime Tracker")
                                .size(11.5)
                                .color(Color32::from_rgb(100, 116, 139)),
                        );
                    });
                });
            });

        // Main Body
        egui::CentralPanel::default()
            .frame(
                egui::Frame::none()
                    .fill(Color32::from_rgb(11, 14, 20))
                    .inner_margin(egui::Margin::symmetric(18.0, 14.0)),
            )
            .show(ctx, |ui| {
                // Toolbar
                ui.horizontal_wrapped(|ui| {
                    let search = egui::TextEdit::singleline(&mut self.search_query)
                        .hint_text("Search games...")
                        .desired_width(210.0);
                    ui.add(search);

                    ui.add_space(6.0);
                    for (tab, label) in [
                        (FilterTab::All, "All"),
                        (FilterTab::PcGame, "PC Games"),
                        (FilterTab::Emulator, "Ports"),
                        (FilterTab::Roblox, "Roblox"),
                    ] {
                        let selected = self.filter == tab;
                        if ui.selectable_label(selected, label).clicked() {
                            self.filter = tab;
                        }
                    }

                    ui.add_space(10.0);
                    if ui.button("+ Add Game").clicked() {
                        self.open_add_dialog();
                    }
                    if ui.button("Rescan Drives").clicked() {
                        let before = self.store.games.len();
                        self.store.games =
                            scan_known_games(&self.store.settings.scan_dirs, &self.store.games);
                        let added = self.store.games.len().saturating_sub(before);
                        let _ = save_store(&self.store);
                        self.refresh_gpu_cache();
                        self.set_status(format!("Rescan complete (+{added} new)"));
                    }
                    if ui.button("Force GTX 1650 All").clicked() {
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

                    ui.add_space(8.0);
                    if ui
                        .checkbox(
                            &mut self.store.settings.auto_force_nvidia,
                            "Auto-force GPU",
                        )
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

                ui.add_space(14.0);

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
                        ui.label(
                            RichText::new("No matching games. Click '+ Add Game' or 'Rescan Drives'.")
                                .size(15.0)
                                .color(Color32::from_rgb(148, 163, 184)),
                        );
                    });
                    return;
                }

                // Game Grid
                egui::ScrollArea::vertical().show(ui, |ui| {
                    let avail = ui.available_width();
                    let card_w = 320.0;
                    let spacing = 14.0;
                    let cols = ((avail + spacing) / (card_w + spacing)).floor().max(1.0_f32) as usize;

                    for chunk in visible_games.chunks(cols) {
                        ui.horizontal(|ui| {
                            for game in chunk {
                                self.render_game_card(ui, ctx, game, card_w);
                                ui.add_space(spacing);
                            }
                        });
                        ui.add_space(spacing);
                    }
                });
            });

        self.render_edit_modal(ctx);
    }
}

impl GameManagerApp {
    fn render_game_card(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        game: &GameEntry,
        width: f32,
    ) {
        let is_running = self.running_ids.contains(&game.id);
        let gpu_ok = *self.gpu_forced_cache.get(&game.id).unwrap_or(&false);
        let exists = Path::new(&game.exe_path).is_file();
        let cover_tex = self.load_cover_texture(ctx, game);

        let card_frame = egui::Frame::none()
            .fill(Color32::from_rgb(22, 27, 38))
            .stroke(Stroke::new(
                1.0,
                if is_running {
                    Color32::from_rgb(34, 197, 94)
                } else {
                    Color32::from_rgb(38, 46, 63)
                },
            ))
            .rounding(Rounding::same(12.0))
            .inner_margin(egui::Margin::same(12.0));

        card_frame.show(ui, |ui| {
            ui.set_width(width - 26.0);

            // Cover banner
            let banner_size = Vec2::new(width - 26.0, 128.0);
            if let Some(tex) = cover_tex {
                ui.add(
                    egui::Image::new(&tex)
                        .fit_to_exact_size(banner_size)
                        .rounding(Rounding::same(8.0)),
                );
            } else {
                let (rect, _) = ui.allocate_exact_size(banner_size, egui::Sense::hover());
                let accent = banner_color(&game.name);
                ui.painter().rect_filled(rect, Rounding::same(8.0), accent);
                let initials: String = game
                    .name
                    .split_whitespace()
                    .take(3)
                    .filter_map(|w| w.chars().next())
                    .collect::<String>()
                    .to_uppercase();
                ui.painter().text(
                    rect.center(),
                    egui::Align2::CENTER_CENTER,
                    initials,
                    FontId::proportional(34.0),
                    Color32::from_rgba_unmultiplied(255, 255, 255, 210),
                );
                ui.painter().text(
                    rect.left_bottom() + Vec2::new(10.0, -8.0),
                    egui::Align2::LEFT_BOTTOM,
                    game.category.label(),
                    FontId::proportional(11.0),
                    Color32::from_rgba_unmultiplied(255, 255, 255, 190),
                );
            }

            ui.add_space(10.0);
            ui.label(
                RichText::new(&game.name)
                    .size(16.0)
                    .strong()
                    .color(Color32::from_rgb(241, 245, 249)),
            );

            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(format!(
                        "Played: {}  •  Runs: {}",
                        format_playtime(game.playtime_seconds),
                        game.launch_count
                    ))
                    .size(11.5)
                    .color(Color32::from_rgb(148, 163, 184)),
                );
            });

            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if gpu_ok {
                    small_badge(ui, "GTX 1650 Forced", Color32::from_rgb(22, 101, 52));
                } else if ui
                    .small_button("Force GTX 1650")
                    .on_hover_text("Set Windows High Performance GPU preference")
                    .clicked()
                {
                    if set_nvidia_forced(&game.exe_path).is_ok() {
                        self.gpu_forced_cache.insert(game.id.clone(), true);
                        self.set_status(format!("Forced GTX 1650 for {}", game.name));
                    }
                }
                if !exists {
                    small_badge(ui, "EXE Missing", Color32::from_rgb(153, 27, 27));
                }
            });

            ui.add_space(10.0);

            // Primary Play button
            let play_btn = egui::Button::new(
                RichText::new(if is_running { "● RUNNING" } else { "▶ PLAY" })
                    .size(14.0)
                    .strong()
                    .color(Color32::WHITE),
            )
            .fill(if is_running {
                Color32::from_rgb(21, 128, 61)
            } else if exists {
                Color32::from_rgb(37, 99, 235)
            } else {
                Color32::from_rgb(71, 85, 105)
            })
            .min_size(Vec2::new(ui.available_width(), 34.0))
            .rounding(Rounding::same(8.0));

            if ui.add_enabled(exists && !is_running, play_btn).clicked() {
                self.launch(ctx, &game.id);
            }

            ui.add_space(6.0);

            // Secondary actions
            ui.horizontal_wrapped(|ui| {
                if let Some(cfg) = &game.config_path {
                    if ui.small_button("Config").clicked() {
                        open_file_default(cfg);
                    }
                }
                if ui.small_button("Folder").clicked() {
                    open_path(&game.working_dir);
                }
                if ui.small_button("Cover").clicked() {
                    if let Some(img) = rfd::FileDialog::new()
                        .add_filter("Image", &["png", "jpg", "jpeg", "bmp", "ico"])
                        .set_title("Choose Cover Image")
                        .pick_file()
                    {
                        if let Some(g) = self.store.games.iter_mut().find(|x| x.id == game.id) {
                            g.cover_path = Some(img.to_string_lossy().to_string());
                        }
                        self.cover_textures.remove(&game.id);
                        let _ = save_store(&self.store);
                        self.set_status(format!("Updated cover for {}", game.name));
                    }
                }
                if ui.small_button("Shortcut").clicked() {
                    match create_desktop_shortcut(&game.name, &game.exe_path, &game.working_dir) {
                        Ok(()) => {
                            self.set_status(format!("Desktop shortcut created for {}", game.name))
                        }
                        Err(e) => self.set_status(format!("Shortcut error: {e}")),
                    }
                }
                if ui.small_button("Edit").clicked() {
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
                if ui.small_button("Remove").clicked() {
                    self.store.games.retain(|g| g.id != game.id);
                    let _ = save_store(&self.store);
                    self.set_status(format!("Removed {} from library", game.name));
                }
            });
        });
    }

    fn render_edit_modal(&mut self, ctx: &egui::Context) {
        let Some(mut modal) = self.edit_modal.take() else {
            return;
        };
        let mut keep_open = true;
        let mut save_clicked = false;

        egui::Window::new(if modal.editing_id.is_some() {
            "Edit Game"
        } else {
            "Add Game"
        })
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
        .show(ctx, |ui| {
            ui.set_min_width(430.0);
            egui::Grid::new("edit_grid")
                .num_columns(2)
                .spacing([10.0, 8.0])
                .show(ui, |ui| {
                    ui.label("Name:");
                    ui.text_edit_singleline(&mut modal.name);
                    ui.end_row();

                    ui.label("Executable:");
                    ui.text_edit_singleline(&mut modal.exe_path);
                    ui.end_row();

                    ui.label("Working Dir:");
                    ui.text_edit_singleline(&mut modal.working_dir);
                    ui.end_row();

                    ui.label("Launch Args:");
                    ui.text_edit_singleline(&mut modal.args);
                    ui.end_row();

                    ui.label("Config / Log:");
                    ui.text_edit_singleline(&mut modal.config_path);
                    ui.end_row();

                    ui.label("Category:");
                    ui.horizontal(|ui| {
                        ui.selectable_value(&mut modal.category, GameCategory::PcGame, "PC Game");
                        ui.selectable_value(&mut modal.category, GameCategory::Emulator, "Port");
                        ui.selectable_value(&mut modal.category, GameCategory::Roblox, "Roblox");
                        ui.selectable_value(&mut modal.category, GameCategory::Other, "Other");
                    });
                    ui.end_row();
                });

            ui.add_space(12.0);
            ui.horizontal(|ui| {
                if ui.button("Save").clicked() {
                    save_clicked = true;
                    keep_open = false;
                }
                if ui.button("Cancel").clicked() {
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
}

fn apply_dark_theme(ctx: &egui::Context) {
    let mut visuals = egui::Visuals::dark();
    visuals.window_fill = Color32::from_rgb(16, 20, 28);
    visuals.panel_fill = Color32::from_rgb(11, 14, 20);
    visuals.widgets.noninteractive.bg_fill = Color32::from_rgb(22, 27, 38);
    visuals.widgets.inactive.bg_fill = Color32::from_rgb(30, 38, 54);
    visuals.widgets.hovered.bg_fill = Color32::from_rgb(44, 56, 78);
    visuals.widgets.active.bg_fill = Color32::from_rgb(37, 99, 235);
    visuals.selection.bg_fill = Color32::from_rgb(37, 99, 235);
    ctx.set_visuals(visuals);
}

fn pill(ui: &mut egui::Ui, text: &str, dot_color: Color32) {
    egui::Frame::none()
        .fill(Color32::from_rgb(23, 29, 41))
        .stroke(Stroke::new(1.0_f32, Color32::from_rgb(40, 50, 68)))
        .rounding(Rounding::same(16.0))
        .inner_margin(egui::Margin::symmetric(10.0, 4.0))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                let (rect, _) = ui.allocate_exact_size(Vec2::splat(8.0), egui::Sense::hover());
                ui.painter().circle_filled(rect.center(), 4.0, dot_color);
                ui.label(
                    RichText::new(text)
                        .size(12.0)
                        .color(Color32::from_rgb(226, 232, 240)),
                );
            });
        });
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

fn banner_color(name: &str) -> Color32 {
    let palette = [
        Color32::from_rgb(30, 58, 138),
        Color32::from_rgb(88, 28, 135),
        Color32::from_rgb(15, 118, 110),
        Color32::from_rgb(153, 27, 27),
        Color32::from_rgb(51, 65, 85),
        Color32::from_rgb(67, 56, 202),
    ];
    let hash: usize = name.bytes().map(|b| b as usize).sum();
    palette[hash % palette.len()]
}
