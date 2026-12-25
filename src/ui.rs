use crate::config_manager::{
    backup::{create_backup, list_backups, restore_backup, BackupEntry},
    detect_configs_for_game, diff_lines,
    profiles::{apply_config_profile, list_config_profiles, save_config_profile, SavedConfigProfile},
};
use crate::crash_monitor::{scan_windows_crash_events, troubleshooting_tips_for_crash};
use crate::firewall::{is_internet_blocked, set_internet_blocked};
use crate::hardware::{fmt_opt_f32, fmt_opt_u32, HardwareHistory, HardwareMonitor};
use crate::icon_extract::extract_best_logo;
use crate::library::{
    collect_all_collections, discover_all_games, export_library_json, find_duplicates,
    find_missing_exes, import_library_json, sort_games, SortBy,
};
use crate::models::{
    app_data_dir, format_timestamp, stats_db_path, AppTheme, CardDensity, GameCategory, GameEntry,
    GameSource, HardwareStats, LibraryStore, PerformanceProfileKind,
};
use crate::performance::diagnostics::{
    apply_fix, build_antigravity_prompt, run_diagnostics, scan_top_ram_apps, Finding, FixAction,
    OptimizerReport, ProcessRamItem, Severity,
};
use crate::performance::profiles::{
    apply_profile, restore_default_profile, rollback_previous_profile, spec_for_profile,
};
use crate::statistics::{
    database::{CrashRecord, SessionRecord, StatsDb},
    reports::{summarize_sessions, StatsSummary},
    sessions::{launch_and_track_session, SessionCompletedEvent},
};
use crate::storage::{analyze_storage, format_bytes, GameStorageItem};
use crate::system_ops::{
    create_desktop_shortcut, format_playtime, is_nvidia_forced, load_store, now_unix_secs,
    open_file_default, open_path, save_store, set_nvidia_forced,
};
use eframe::egui::{
    self, Color32, ColorImage, FontId, Rect, RichText, Rounding, Stroke, TextureHandle,
    TextureOptions, Vec2,
};
use std::collections::{HashMap, HashSet, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NavPage {
    Dashboard,
    Library,
    Performance,
    Statistics,
    Tools,
    Settings,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ToolsTab {
    ConfigManager,
    RamManager,
    StorageAnalyzer,
    CrashHistory,
}

#[derive(PartialEq, Eq, Clone)]
enum FilterTab {
    All,
    Favorites,
    PcGame,
    Emulator,
    Roblox,
    Source(GameSource),
    Collection(String),
}

struct EditModal {
    editing_id: Option<String>,
    name: String,
    exe_path: String,
    working_dir: String,
    args: String,
    config_path: String,
    collections_text: String,
    category: GameCategory,
    is_favorite: bool,
}

#[derive(Clone)]
struct CachedLogo {
    tex: TextureHandle,
    width: u32,
    height: u32,
    tint: Option<Color32>,
    is_light_bg: bool,
}

#[derive(Clone, Copy)]
struct Palette {
    bg_app: Color32,
    bg_chrome: Color32,
    bg_card: Color32,
    bg_surface: Color32,
    border_subtle: Color32,
    border_card: Color32,
    text_primary: Color32,
    text_secondary: Color32,
    text_muted: Color32,
    accent_blue: Color32,
    accent_indigo: Color32,
    accent_green: Color32,
    accent_amber: Color32,
    accent_red: Color32,
    accent_sky: Color32,
}

fn palette_for(theme: AppTheme) -> Palette {
    match theme {
        AppTheme::Dark => Palette {
            bg_app: Color32::from_rgb(11, 14, 20),
            bg_chrome: Color32::from_rgb(15, 19, 27),
            bg_card: Color32::from_rgb(20, 25, 36),
            bg_surface: Color32::from_rgb(26, 33, 47),
            border_subtle: Color32::from_rgb(33, 42, 59),
            border_card: Color32::from_rgb(41, 52, 72),
            text_primary: Color32::from_rgb(241, 245, 249),
            text_secondary: Color32::from_rgb(148, 163, 184),
            text_muted: Color32::from_rgb(100, 116, 139),
            accent_blue: Color32::from_rgb(37, 99, 235),
            accent_indigo: Color32::from_rgb(79, 70, 229),
            accent_green: Color32::from_rgb(34, 197, 94),
            accent_amber: Color32::from_rgb(245, 158, 11),
            accent_red: Color32::from_rgb(239, 68, 68),
            accent_sky: Color32::from_rgb(56, 189, 248),
        },
        AppTheme::Light => Palette {
            bg_app: Color32::from_rgb(241, 245, 249),
            bg_chrome: Color32::from_rgb(255, 255, 255),
            bg_card: Color32::from_rgb(255, 255, 255),
            bg_surface: Color32::from_rgb(226, 232, 240),
            border_subtle: Color32::from_rgb(203, 213, 225),
            border_card: Color32::from_rgb(190, 202, 218),
            text_primary: Color32::from_rgb(15, 23, 42),
            text_secondary: Color32::from_rgb(71, 85, 105),
            text_muted: Color32::from_rgb(100, 116, 139),
            accent_blue: Color32::from_rgb(37, 99, 235),
            accent_indigo: Color32::from_rgb(79, 70, 229),
            accent_green: Color32::from_rgb(22, 163, 74),
            accent_amber: Color32::from_rgb(217, 119, 6),
            accent_red: Color32::from_rgb(220, 38, 38),
            accent_sky: Color32::from_rgb(2, 132, 199),
        },
    }
}

pub struct GameManagerApp {
    store: LibraryStore,
    stats: HardwareStats,
    shared_stats: Arc<Mutex<HardwareStats>>,
    poll_interval_ms: Arc<Mutex<u64>>,
    history: HardwareHistory,
    rx_stats: Receiver<HardwareStats>,
    rx_game_done: Receiver<SessionCompletedEvent>,
    tx_game_done: Sender<SessionCompletedEvent>,
    rx_storage: Option<Receiver<Vec<GameStorageItem>>>,
    rx_discovery: Option<Receiver<(Vec<GameEntry>, String)>>,
    rx_firewall: Option<Receiver<(String, bool, Result<String, String>)>>,
    running_ids: HashSet<String>,
    gpu_forced_cache: HashMap<String, bool>,
    net_blocked_cache: HashMap<String, bool>,
    cover_textures: HashMap<String, Option<TextureHandle>>,
    logo_textures: HashMap<String, Option<CachedLogo>>,
    app_logo: Option<TextureHandle>,
    active_page: NavPage,
    tools_tab: ToolsTab,
    search_query: String,
    filter: FilterTab,
    sort_by: SortBy,
    status_msg: String,
    status_is_error: bool,
    status_time: Instant,
    edit_modal: Option<EditModal>,
    optimizer_report: Option<OptimizerReport>,
    last_session_report: Option<SessionRecord>,
    sessions_cache: Vec<SessionRecord>,
    stats_summary: StatsSummary,
    crashes_cache: Vec<CrashRecord>,
    storage_cache: Vec<GameStorageItem>,
    storage_scanning: bool,
    discovery_scanning: bool,
    ram_apps_cache: Vec<ProcessRamItem>,
    selected_config_game_id: Option<String>,
    selected_config_path: Option<PathBuf>,
    config_backups: Vec<BackupEntry>,
    config_profiles: Vec<SavedConfigProfile>,
    new_profile_name: String,
    diff_preview: Option<(String, Vec<(char, String)>)>,
    last_gpu_check: Instant,
    maximize_frames_left: u8,
}

impl GameManagerApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let mut store = load_store();
        apply_theme(&cc.egui_ctx, store.settings.theme);

        // Recover any orphaned active sessions from unexpected shutdowns before opening UI
        let mut sessions_cache = Vec::new();
        let mut crashes_cache = Vec::new();
        let mut startup_status = "Ready".to_string();
        if let Ok(db) = StatsDb::open_default() {
            if let Ok(recovered) = db.recover_incomplete_sessions() {
                if !recovered.is_empty() {
                    for rec in &recovered {
                        if let Some(g) = store.games.iter_mut().find(|g| g.id == rec.game_id) {
                            g.playtime_seconds += rec.duration_secs;
                        }
                    }
                    let _ = save_store(&store);
                    startup_status = format!(
                        "Recovered {} incomplete session(s) after unexpected exit",
                        recovered.len()
                    );
                }
            }
            sessions_cache = db.list_sessions(200).unwrap_or_default();
            crashes_cache = db.list_crashes(100).unwrap_or_default();
        }
        let stats_summary = summarize_sessions(&sessions_cache);

        if store.games.is_empty() {
            let (discovered, _sum) = discover_all_games(&store.settings.scan_dirs, &store.games);
            store.games = discovered;
            let _ = save_store(&store);
        }

        let shared_stats = Arc::new(Mutex::new(HardwareStats::default()));
        let poll_interval_ms = Arc::new(Mutex::new(store.settings.poll_interval_ms.clamp(1000, 15000)));
        let (tx_stats, rx_stats) = mpsc::channel();
        let ctx_clone = cc.egui_ctx.clone();
        let shared_clone = Arc::clone(&shared_stats);
        let interval_clone = Arc::clone(&poll_interval_ms);

        std::thread::spawn(move || {
            let mut monitor = HardwareMonitor::new();
            loop {
                let s = monitor.poll();
                if let Ok(mut guard) = shared_clone.lock() {
                    *guard = s.clone();
                }
                if tx_stats.send(s).is_err() {
                    break;
                }
                ctx_clone.request_repaint();
                let ms = interval_clone
                    .lock()
                    .map(|g| (*g).clamp(1000, 15000))
                    .unwrap_or(2500);
                std::thread::sleep(Duration::from_millis(ms));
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

        let first_cfg_game = store.games.first().map(|g| g.id.clone());

        let mut app = Self {
            store,
            stats: HardwareStats::default(),
            shared_stats,
            poll_interval_ms,
            history: HardwareHistory::default(),
            rx_stats,
            rx_game_done,
            tx_game_done,
            rx_storage: None,
            rx_discovery: None,
            rx_firewall: None,
            running_ids: HashSet::new(),
            gpu_forced_cache: HashMap::new(),
            net_blocked_cache: HashMap::new(),
            cover_textures: HashMap::new(),
            logo_textures: HashMap::new(),
            app_logo,
            active_page: NavPage::Dashboard,
            tools_tab: ToolsTab::ConfigManager,
            search_query: String::new(),
            filter: FilterTab::All,
            sort_by: SortBy::Name,
            status_msg: startup_status,
            status_is_error: false,
            status_time: Instant::now(),
            edit_modal: None,
            optimizer_report: None,
            last_session_report: None,
            sessions_cache,
            stats_summary,
            crashes_cache,
            storage_cache: Vec::new(),
            storage_scanning: false,
            discovery_scanning: false,
            ram_apps_cache: Vec::new(),
            selected_config_game_id: first_cfg_game,
            selected_config_path: None,
            config_backups: Vec::new(),
            config_profiles: Vec::new(),
            new_profile_name: String::new(),
            diff_preview: None,
            last_gpu_check: Instant::now() - Duration::from_secs(60),
            maximize_frames_left: 0,
        };
        app.refresh_gpu_cache();
        app.refresh_diagnostics(None);
        app.refresh_config_selection();
        if app.store.settings.auto_scan_on_start {
            app.start_background_discovery();
        }
        if app.store.settings.launch_minimized {
            cc.egui_ctx
                .send_viewport_cmd(egui::ViewportCommand::Minimized(true));
        } else if app.store.settings.open_maximized {
            // Re-send Maximized(true) on the first couple of rendered frames so Windows/winit
            // doesn't revert to inner_size on 125% DPI displays.
            app.maximize_frames_left = 3;
        }
        app
    }

    pub fn set_page(&mut self, page: NavPage) {
        self.active_page = page;
        if page == NavPage::Performance {
            self.refresh_diagnostics(None);
        } else if page == NavPage::Statistics {
            self.reload_db_caches();
        } else if page == NavPage::Tools {
            match self.tools_tab {
                ToolsTab::ConfigManager => self.refresh_config_selection(),
                ToolsTab::RamManager => self.ram_apps_cache = scan_top_ram_apps(),
                ToolsTab::StorageAnalyzer if self.storage_cache.is_empty() && !self.storage_scanning => {
                    self.start_storage_scan();
                }
                ToolsTab::CrashHistory => self.reload_db_caches(),
                _ => {}
            }
        }
    }

    fn set_status(&mut self, msg: impl Into<String>) {
        self.status_msg = msg.into();
        self.status_is_error = false;
        self.status_time = Instant::now();
    }

    fn set_error(&mut self, msg: impl Into<String>) {
        self.status_msg = msg.into();
        self.status_is_error = true;
        self.status_time = Instant::now();
    }

    fn refresh_gpu_cache(&mut self) {
        self.gpu_forced_cache.clear();
        self.net_blocked_cache.clear();
        for g in &self.store.games {
            self.gpu_forced_cache
                .insert(g.id.clone(), is_nvidia_forced(&g.exe_path));
            self.net_blocked_cache
                .insert(g.id.clone(), is_internet_blocked(&g.id));
        }
        self.last_gpu_check = Instant::now();
    }

    fn toggle_game_internet(&mut self, game: GameEntry, block: bool) {
        if self.rx_firewall.is_some() {
            self.set_status("Waiting for previous firewall prompt to finish...");
            return;
        }
        let game_id = game.id.clone();
        let (tx, rx) = mpsc::channel();
        self.rx_firewall = Some(rx);
        self.set_status(if block {
            format!("Approve UAC prompt to block internet for {}...", game.name)
        } else {
            format!("Approve UAC prompt to allow internet for {}...", game.name)
        });
        std::thread::spawn(move || {
            let res = set_internet_blocked(&game, block);
            let _ = tx.send((game_id, block, res));
        });
    }

    fn refresh_diagnostics(&mut self, focus_game_id: Option<&str>) {
        self.optimizer_report = Some(run_diagnostics(&self.store, &self.stats, focus_game_id));
    }

    fn reload_db_caches(&mut self) {
        if let Ok(db) = StatsDb::open_default() {
            self.sessions_cache = db.list_sessions(200).unwrap_or_default();
            self.stats_summary = summarize_sessions(&self.sessions_cache);
            self.crashes_cache = db.list_crashes(100).unwrap_or_default();
        }
    }

    fn refresh_config_selection(&mut self) {
        let Some(gid) = self.selected_config_game_id.clone() else {
            self.config_backups.clear();
            self.config_profiles.clear();
            return;
        };
        if let Some(g) = self.store.games.iter().find(|x| x.id == gid) {
            if self.selected_config_path.is_none()
                || !self
                    .selected_config_path
                    .as_ref()
                    .is_some_and(|p| p.is_file())
            {
                self.selected_config_path = detect_configs_for_game(g).into_iter().next();
            }
            self.config_backups = list_backups(&gid);
            self.config_profiles = list_config_profiles(&gid);
        }
    }

    fn start_storage_scan(&mut self) {
        if self.storage_scanning {
            return;
        }
        let games = self.store.games.clone();
        let (tx, rx) = mpsc::channel();
        self.rx_storage = Some(rx);
        self.storage_scanning = true;
        self.set_status("Scanning game installation sizes...");
        std::thread::spawn(move || {
            let items = analyze_storage(&games);
            let _ = tx.send(items);
        });
    }

    fn start_background_discovery(&mut self) {
        if self.discovery_scanning {
            return;
        }
        let scan_dirs = self.store.settings.scan_dirs.clone();
        let existing = self.store.games.clone();
        let (tx, rx) = mpsc::channel();
        self.rx_discovery = Some(rx);
        self.discovery_scanning = true;
        self.set_status("Scanning Steam, Epic, GOG, Xbox, Ubisoft & local folders...");
        std::thread::spawn(move || {
            let (games, sum) = discover_all_games(&scan_dirs, &existing);
            let msg = format!(
                "Scan complete (+{} new: Steam {}, Epic {}, GOG {}, Xbox {}, Ubisoft {}, Local {})",
                sum.added_total,
                sum.added_steam,
                sum.added_epic,
                sum.added_gog,
                sum.added_xbox,
                sum.added_ubisoft,
                sum.added_local
            );
            let _ = tx.send((games, msg));
        });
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
            let bytes = fs::read(p).ok()?;
            let img = image::load_from_memory(&bytes).ok()?.to_rgba8();
            let size = [img.width() as usize, img.height() as usize];
            let ci = ColorImage::from_rgba_unmultiplied(size, img.as_raw());
            Some(ctx.load_texture(format!("cover_{}", game.id), ci, TextureOptions::LINEAR))
        });
        self.cover_textures.insert(game.id.clone(), handle.clone());
        handle
    }

    fn load_game_logo(&mut self, ctx: &egui::Context, game: &GameEntry) -> Option<CachedLogo> {
        if let Some(cached) = self.logo_textures.get(&game.id) {
            return cached.clone();
        }
        let mut candidates: Vec<String> = vec![game.exe_path.clone()];
        if let Some(watch) = &game.watch_process_name {
            let sibling = Path::new(&game.working_dir).join(watch);
            if sibling.is_file() {
                candidates.push(sibling.to_string_lossy().to_string());
            }
        }
        if let Some(fname) = Path::new(&game.exe_path).file_name().and_then(|n| n.to_str()) {
            if let Some(stripped) = fname.strip_prefix("Play ") {
                let sibling = Path::new(&game.working_dir).join(stripped);
                if sibling.is_file() {
                    candidates.push(sibling.to_string_lossy().to_string());
                }
            }
        }
        let refs: Vec<&str> = candidates.iter().map(|s| s.as_str()).collect();
        let cached = extract_best_logo(&refs).map(|logo| {
            let tex = ctx.load_texture(format!("logo_{}", game.id), logo.image, TextureOptions::LINEAR);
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
        if self.running_ids.contains(game_id) {
            self.set_status("Game is already running.");
            return;
        }
        let Some(idx) = self.store.games.iter().position(|g| g.id == game_id) else {
            return;
        };
        let game = self.store.games[idx].clone();
        // Relay completion event and immediately wake egui so hidden window auto-reopens fast
        let (tx_relay, rx_relay) = mpsc::channel();
        let tx_main = self.tx_game_done.clone();
        let ctx_wake = ctx.clone();
        std::thread::spawn(move || {
            if let Ok(ev) = rx_relay.recv() {
                let _ = tx_main.send(ev);
                ctx_wake.request_repaint();
            }
        });

        match launch_and_track_session(
            game.clone(),
            self.store.settings.auto_force_nvidia,
            Arc::clone(&self.shared_stats),
            tx_relay,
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
                if self.store.settings.hide_and_restore_on_game {
                    // Hide cleanly while keeping background session tracker alive
                    ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
                } else if self.store.settings.minimize_on_launch {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
                }
            }
            Err(e) => self.set_error(e),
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
                collections_text: String::new(),
                category: GameCategory::PcGame,
                is_favorite: false,
            });
        }
    }

    fn handle_shortcuts(&mut self, ctx: &egui::Context) {
        if ctx.wants_keyboard_input() {
            return;
        }
        let (ctrl1, ctrl2, ctrl3, ctrl4, ctrl5, ctrl6, f5) = ctx.input(|i| {
            let c = i.modifiers.ctrl || i.modifiers.command;
            (
                c && i.key_pressed(egui::Key::Num1),
                c && i.key_pressed(egui::Key::Num2),
                c && i.key_pressed(egui::Key::Num3),
                c && i.key_pressed(egui::Key::Num4),
                c && i.key_pressed(egui::Key::Num5),
                c && i.key_pressed(egui::Key::Num6),
                i.key_pressed(egui::Key::F5),
            )
        });
        if ctrl1 {
            self.set_page(NavPage::Dashboard);
        } else if ctrl2 {
            self.set_page(NavPage::Library);
        } else if ctrl3 {
            self.set_page(NavPage::Performance);
        } else if ctrl4 {
            self.set_page(NavPage::Statistics);
        } else if ctrl5 {
            self.set_page(NavPage::Tools);
        } else if ctrl6 {
            self.set_page(NavPage::Settings);
        } else if f5 {
            self.refresh_gpu_cache();
            self.refresh_diagnostics(None);
            self.set_status("Refreshed diagnostics & GPU status");
        }
    }
}

impl eframe::App for GameManagerApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if self.maximize_frames_left > 0 {
            self.maximize_frames_left -= 1;
            ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(true));
        }
        self.handle_shortcuts(ctx);

        // Drain hardware telemetry updates
        let mut stats_updated = false;
        while let Ok(s) = self.rx_stats.try_recv() {
            self.history.push(&s);
            self.stats = s;
            stats_updated = true;
        }
        if stats_updated {
            if let Some(ref rep) = self.optimizer_report {
                let focus = rep.focus_game_id.clone();
                if self.active_page == NavPage::Performance
                    || self.active_page == NavPage::Dashboard
                    || rep.pc_findings.is_empty()
                {
                    self.optimizer_report =
                        Some(run_diagnostics(&self.store, &self.stats, focus.as_deref()));
                }
            }
        }

        // Drain finished sessions
        while let Ok(ev) = self.rx_game_done.try_recv() {
            self.running_ids.remove(&ev.record.game_id);
            if let Some(g) = self.store.games.iter_mut().find(|g| g.id == ev.record.game_id) {
                g.playtime_seconds += ev.record.duration_secs;
                let _ = save_store(&self.store);
            }
            let status_note = if ev.crash.is_some() {
                format!(
                    "{} exited abnormally (+{}) — check Crash History",
                    ev.record.game_name,
                    format_playtime(ev.record.duration_secs)
                )
            } else {
                format!(
                    "{} closed (+{})",
                    ev.record.game_name,
                    format_playtime(ev.record.duration_secs)
                )
            };
            if ev.crash.is_some() {
                self.set_error(status_note);
            } else {
                self.set_status(status_note);
            }
            self.last_session_report = Some(ev.record);
            self.reload_db_caches();

            // Auto-reopen and focus Game Hub when the last running game closes
            if self.running_ids.is_empty()
                && (self.store.settings.hide_and_restore_on_game
                    || self.store.settings.minimize_on_launch)
            {
                ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                if self.store.settings.open_maximized {
                    self.maximize_frames_left = 2;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(true));
                }
                ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            }
        }

        // Drain async storage scan
        if let Some(rx) = &self.rx_storage {
            if let Ok(items) = rx.try_recv() {
                self.storage_cache = items;
                self.storage_scanning = false;
                self.rx_storage = None;
                self.set_status(format!(
                    "Storage analysis complete ({} games)",
                    self.storage_cache.len()
                ));
            }
        }

        // Drain async firewall update
        if let Some(rx) = &self.rx_firewall {
            if let Ok((game_id, blocked, res)) = rx.try_recv() {
                self.rx_firewall = None;
                match res {
                    Ok(msg) => {
                        self.net_blocked_cache.insert(game_id, blocked);
                        self.set_status(msg);
                    }
                    Err(e) => self.set_error(e),
                }
            }
        }

        // Drain async library discovery
        if let Some(rx) = &self.rx_discovery {
            if let Ok((games, msg)) = rx.try_recv() {
                self.store.games = games;
                let _ = save_store(&self.store);
                self.refresh_gpu_cache();
                self.discovery_scanning = false;
                self.rx_discovery = None;
                self.set_status(msg);
            }
        }

        if self.last_gpu_check.elapsed() > Duration::from_secs(15) {
            self.refresh_gpu_cache();
        }

        let pal = palette_for(self.store.settings.theme);
        let viewport_w = ctx.screen_rect().width();

        // Top Header & Live Telemetry
        egui::TopBottomPanel::top("top_bar")
            .frame(
                egui::Frame::none()
                    .fill(pal.bg_chrome)
                    .stroke(Stroke::new(1.0_f32, pal.border_subtle))
                    .inner_margin(egui::Margin::symmetric(14.0, 9.0)),
            )
            .show(ctx, |ui| {
                self.render_top_bar(ui, &pal, viewport_w);
            });

        // Bottom Status Bar
        egui::TopBottomPanel::bottom("status_bar")
            .frame(
                egui::Frame::none()
                    .fill(pal.bg_chrome)
                    .stroke(Stroke::new(1.0_f32, pal.border_subtle))
                    .inner_margin(egui::Margin::symmetric(14.0, 6.0)),
            )
            .show(ctx, |ui| {
                self.render_status_bar(ui, &pal, viewport_w);
            });

        // Responsive Navigation: Left sidebar on normal/wide windows, top bar on narrow windows
        if viewport_w >= 860.0 {
            egui::SidePanel::left("nav_sidebar")
                .exact_width(172.0)
                .frame(
                    egui::Frame::none()
                        .fill(pal.bg_chrome)
                        .stroke(Stroke::new(1.0_f32, pal.border_subtle))
                        .inner_margin(egui::Margin::symmetric(10.0, 12.0)),
                )
                .show(ctx, |ui| {
                    self.render_sidebar(ui, &pal);
                });
        } else {
            egui::TopBottomPanel::top("compact_nav")
                .frame(
                    egui::Frame::none()
                        .fill(pal.bg_chrome)
                        .stroke(Stroke::new(1.0_f32, pal.border_subtle))
                        .inner_margin(egui::Margin::symmetric(10.0, 6.0)),
                )
                .show(ctx, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = Vec2::new(6.0, 4.0);
                        for (page, label) in nav_items() {
                            let sel = self.active_page == page;
                            if ui
                                .add(nav_chip_btn(label, sel, &pal, 0.0))
                                .clicked()
                            {
                                self.set_page(page);
                            }
                        }
                    });
                });
        }

        // Main Workspace
        egui::CentralPanel::default()
            .frame(
                egui::Frame::none()
                    .fill(pal.bg_app)
                    .inner_margin(egui::Margin::symmetric(16.0, 12.0)),
            )
            .show(ctx, |ui| {
                match self.active_page {
                    NavPage::Dashboard => self.render_dashboard(ui, ctx, &pal),
                    NavPage::Library => self.render_library(ui, ctx, &pal),
                    NavPage::Performance => self.render_performance(ui, ctx, &pal),
                    NavPage::Statistics => self.render_statistics(ui, &pal),
                    NavPage::Tools => self.render_tools(ui, &pal),
                    NavPage::Settings => self.render_settings(ui, ctx, &pal),
                }
            });

        self.render_edit_modal(ctx, &pal);
    }
}

fn nav_items() -> [(NavPage, &'static str); 6] {
    [
        (NavPage::Dashboard, "Dashboard"),
        (NavPage::Library, "Game Library"),
        (NavPage::Performance, "Performance"),
        (NavPage::Statistics, "Statistics"),
        (NavPage::Tools, "Tools"),
        (NavPage::Settings, "Settings"),
    ]
}

impl GameManagerApp {
    fn render_sidebar(&mut self, ui: &mut egui::Ui, pal: &Palette) {
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 6.0;
            ui.label(
                RichText::new("NAVIGATION")
                    .size(10.5)
                    .strong()
                    .color(pal.text_muted),
            );
            ui.add_space(2.0);
            for (idx, (page, label)) in nav_items().into_iter().enumerate() {
                let sel = self.active_page == page;
                let resp = ui
                    .add(nav_chip_btn(label, sel, pal, ui.available_width()))
                    .on_hover_text(format!("Shortcut: Ctrl+{}", idx + 1));
                if resp.clicked() {
                    self.set_page(page);
                }
            }

            ui.with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| {
                ui.spacing_mut().item_spacing.y = 6.0;
                if ui
                    .add(styled_btn("Copy Diagnostics", pal, ui.available_width(), 28.0, false))
                    .on_hover_text("Copy live telemetry & findings for Antigravity chat")
                    .clicked()
                {
                    let rep = self
                        .optimizer_report
                        .clone()
                        .unwrap_or_else(|| run_diagnostics(&self.store, &self.stats, None));
                    let prompt = build_antigravity_prompt(&rep, &self.store, &self.stats);
                    ui.ctx().copy_text(prompt);
                    self.set_status("Copied diagnostics snapshot to clipboard!");
                }

                let score = self.optimizer_report.as_ref().map(|r| r.score).unwrap_or(0);
                let sc_col = score_color(score, pal);
                egui::Frame::none()
                    .fill(pal.bg_surface)
                    .stroke(Stroke::new(1.0_f32, pal.border_subtle))
                    .rounding(Rounding::same(8.0))
                    .inner_margin(egui::Margin::symmetric(10.0, 8.0))
                    .show(ui, |ui| {
                        ui.set_width((ui.available_width()).max(110.0));
                        ui.label(
                            RichText::new("PC HEALTH")
                                .size(10.0)
                                .strong()
                                .color(pal.text_muted),
                        );
                        ui.label(
                            RichText::new(if self.stats.has_data() {
                                format!("{score}/100")
                            } else {
                                "Checking...".into()
                            })
                            .size(16.0)
                            .strong()
                            .color(sc_col),
                        );
                        ui.label(
                            RichText::new(format!("Profile: {}", self.store.settings.active_profile.label()))
                                .size(11.0)
                                .color(pal.text_secondary),
                        );
                    });
            });
        });
    }

    fn render_top_bar(&mut self, ui: &mut egui::Ui, pal: &Palette, viewport_w: f32) {
        let gpu_label = if !self.stats.has_data() {
            "GPU: Checking...".to_string()
        } else if self.stats.gpu_name.is_empty() {
            "GPU: N/A".to_string()
        } else {
            let parts = [
                self.stats.short_gpu_name(),
                fmt_opt_u32(self.stats.gpu_temp_c, "°C"),
                fmt_opt_f32(self.stats.gpu_power_w, 1, "W"),
                fmt_opt_u32(self.stats.gpu_util_pct, "%"),
            ];
            parts.join(" • ")
        };

        let gpu_color = if self.stats.is_five_watt_locked() {
            pal.accent_red
        } else if self
            .stats
            .gpu_temp_c
            .is_some_and(|t| t >= self.store.settings.gpu_temp_warning_c)
        {
            pal.accent_amber
        } else {
            pal.accent_green
        };

        let cpu_ram_label = format!(
            "CPU {} • RAM {} free",
            fmt_opt_f32(self.stats.cpu_usage_pct, 0, "%"),
            fmt_opt_f32(self.stats.ram_free_gb, 1, " GB")
        );
        let ram_color = if self
            .stats
            .ram_free_gb
            .is_some_and(|f| f < self.store.settings.low_ram_warning_gb)
        {
            pal.accent_amber
        } else {
            pal.accent_sky
        };

        let (ac_text, ac_col) = match self.stats.power_online {
            Some(true) => {
                let bat = self
                    .stats
                    .battery_pct
                    .map(|p| {
                        if self.stats.battery_charging == Some(true) {
                            format!("AC • {p}% ⚡")
                        } else {
                            format!("AC • {p}%")
                        }
                    })
                    .unwrap_or_else(|| "AC Plugged In".into());
                (bat, pal.accent_green)
            }
            Some(false) => {
                let bat = self
                    .stats
                    .battery_pct
                    .map(|p| format!("Battery {p}%"))
                    .unwrap_or_else(|| "On Battery!".into());
                (bat, pal.accent_red)
            }
            None => ("Power: N/A".into(), pal.text_muted),
        };

        let app_logo_tex = self.app_logo.clone();
        let brand = |ui: &mut egui::Ui| {
            if let Some(tex) = &app_logo_tex {
                ui.add(
                    egui::Image::new(tex)
                        .fit_to_exact_size(Vec2::splat(24.0))
                        .rounding(Rounding::same(6.0)),
                );
            }
            ui.label(
                RichText::new("GAME HUB")
                    .font(FontId::proportional(17.5))
                    .strong()
                    .color(pal.text_primary),
            );
            egui::Frame::none()
                .fill(pal.bg_surface)
                .rounding(Rounding::same(5.0))
                .inner_margin(egui::Margin::symmetric(5.0, 1.0))
                .show(ui, |ui| {
                    ui.label(RichText::new("v0.2.0").size(10.0).color(pal.text_secondary));
                });
        };

        if viewport_w >= 860.0 {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                brand(ui);
                ui.add_space(8.0);
                pill(ui, &gpu_label, gpu_color, pal);
                pill(ui, &cpu_ram_label, ram_color, pal);
                pill(ui, &ac_text, ac_col, pal);
                if self.discovery_scanning || self.storage_scanning {
                    ui.spinner();
                }
            });
        } else {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                brand(ui);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    pill(ui, &ac_text, ac_col, pal);
                });
            });
            ui.add_space(5.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(6.0, 4.0);
                pill(ui, &gpu_label, gpu_color, pal);
                pill(ui, &cpu_ram_label, ram_color, pal);
            });
        }

        if self.stats.is_five_watt_locked() {
            ui.add_space(5.0);
            alert_banner(
                ui,
                "CRITICAL: GPU power limit locked at ~5W / 300MHz (EC fail-safe). Shut down -> unplug charger -> hold Power 60s to reset.",
                Color32::from_rgb(127, 29, 29),
                Color32::from_rgb(254, 202, 202),
            );
        }
    }

    fn render_status_bar(&self, ui: &mut egui::Ui, pal: &Palette, viewport_w: f32) {
        ui.horizontal(|ui| {
            let count = self.store.games.len();
            let running = self.running_ids.len();
            let prefix = if running > 0 {
                format!("{count} games • {running} running")
            } else {
                format!("{count} games")
            };
            let msg_color = if self.status_is_error {
                pal.accent_red
            } else {
                pal.text_secondary
            };

            if viewport_w >= 720.0 {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(
                        RichText::new("Ctrl+1..6 navigate • F5 refresh • Offline-first")
                            .size(11.0)
                            .color(pal.text_muted),
                    );
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        ui.add(
                            egui::Label::new(
                                RichText::new(format!("{prefix}  •  {}", self.status_msg))
                                    .size(11.8)
                                    .color(msg_color),
                            )
                            .truncate(),
                        );
                    });
                });
            } else {
                ui.add(
                    egui::Label::new(
                        RichText::new(format!("{prefix} • {}", self.status_msg))
                            .size(11.5)
                            .color(msg_color),
                    )
                    .truncate(),
                );
            }
        });
    }

    // -------------------------------------------------------------------------
    // PAGE 1: DASHBOARD
    // -------------------------------------------------------------------------
    fn render_dashboard(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, pal: &Palette) {
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.label(
                    RichText::new("Dashboard")
                        .size(21.0)
                        .strong()
                        .color(pal.text_primary),
                );
                ui.label(
                    RichText::new("Live system health, recent games, and quick actions.")
                        .size(12.2)
                        .color(pal.text_secondary),
                );
                ui.add_space(12.0);

                // Summary KPI Row
                let avail = (ui.available_width() - 12.0).max(260.0);
                let cols = if avail >= 760.0 { 4 } else if avail >= 440.0 { 2 } else { 1 };
                let gap = 12.0;
                let card_w = ((avail - gap * (cols as f32 - 1.0)) / cols as f32).floor();

                let score = self.optimizer_report.as_ref().map(|r| r.score).unwrap_or(0);
                let kpis = [
                    (
                        "GPU",
                        if self.stats.gpu_name.is_empty() {
                            "N/A".into()
                        } else {
                            self.stats.short_gpu_name()
                        },
                        format!(
                            "Temp {} • Util {} • VRAM {}/{}",
                            fmt_opt_u32(self.stats.gpu_temp_c, "°C"),
                            fmt_opt_u32(self.stats.gpu_util_pct, "%"),
                            fmt_opt_u32(self.stats.gpu_mem_used_mb, "M"),
                            fmt_opt_u32(self.stats.gpu_mem_total_mb, "M"),
                        ),
                        pal.accent_green,
                    ),
                    (
                        "CPU",
                        fmt_opt_f32(self.stats.cpu_usage_pct, 0, "%"),
                        format!(
                            "Clock {} • Temp {}",
                            fmt_opt_u32(self.stats.cpu_clock_mhz, " MHz"),
                            fmt_opt_f32(self.stats.cpu_temp_c, 0, "°C")
                        ),
                        pal.accent_sky,
                    ),
                    (
                        "MEMORY",
                        fmt_opt_f32(self.stats.ram_usage_pct, 0, "%"),
                        format!(
                            "{} used / {} total ({} free)",
                            fmt_opt_f32(self.stats.ram_used_gb, 1, " GB"),
                            fmt_opt_f32(self.stats.ram_total_gb, 1, " GB"),
                            fmt_opt_f32(self.stats.ram_free_gb, 1, " GB"),
                        ),
                        pal.accent_blue,
                    ),
                    (
                        "PC HEALTH",
                        if self.stats.has_data() {
                            format!("{score} / 100")
                        } else {
                            "Checking...".into()
                        },
                        format!(
                            "Profile: {} • {} issue(s)",
                            self.store.settings.active_profile.label(),
                            self.optimizer_report
                                .as_ref()
                                .map(|r| r.deductions.len())
                                .unwrap_or(0)
                        ),
                        score_color(score, pal),
                    ),
                ];

                for chunk in kpis.chunks(cols) {
                    ui.horizontal_top(|ui| {
                        ui.spacing_mut().item_spacing.x = gap;
                        for (title, value, sub, col) in chunk {
                            kpi_card(ui, card_w, title, value, sub, *col, pal);
                        }
                    });
                    ui.add_space(gap);
                }

                // Quick Actions strip
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(8.0, 6.0);
                    if ui
                        .add(styled_btn(
                            if self.discovery_scanning { "Scanning..." } else { "Rescan All Stores" },
                            pal,
                            0.0,
                            30.0,
                            true,
                        ))
                        .clicked()
                    {
                        self.start_background_discovery();
                    }
                    if ui.add(styled_btn("Force dGPU All", pal, 0.0, 30.0, false)).clicked() {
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
                        self.set_status(format!("Forced High Performance GPU on {fixed} game(s)"));
                    }
                    if ui.add(styled_btn("Open Performance", pal, 0.0, 30.0, false)).clicked() {
                        self.set_page(NavPage::Performance);
                    }
                    if ui.add(styled_btn("Storage Analyzer", pal, 0.0, 30.0, false)).clicked() {
                        self.tools_tab = ToolsTab::StorageAnalyzer;
                        self.set_page(NavPage::Tools);
                    }
                    if ui.add(styled_btn("+ Add Game", pal, 0.0, 30.0, false)).clicked() {
                        self.open_add_dialog();
                    }
                });

                ui.add_space(14.0);

                // Running games banner (if any)
                if !self.running_ids.is_empty() {
                    let running_names: Vec<String> = self
                        .store
                        .games
                        .iter()
                        .filter(|g| self.running_ids.contains(&g.id))
                        .map(|g| g.name.clone())
                        .collect();
                    alert_banner(
                        ui,
                        &format!("Currently Running: {}", running_names.join(", ")),
                        Color32::from_rgb(20, 83, 45),
                        Color32::WHITE,
                    );
                    ui.add_space(12.0);
                }

                // Drives strip
                if !self.stats.disks.is_empty() {
                    ui.label(
                        RichText::new("STORAGE DRIVES")
                            .size(11.0)
                            .strong()
                            .color(pal.text_muted),
                    );
                    ui.add_space(6.0);
                    let d_cols = (avail / 220.0).floor().clamp(1.0, 4.0) as usize;
                    let d_w = ((avail - gap * (d_cols as f32 - 1.0)) / d_cols as f32).floor();
                    for chunk in self.stats.disks.chunks(d_cols) {
                        ui.horizontal_top(|ui| {
                            ui.spacing_mut().item_spacing.x = gap;
                            for d in chunk {
                                ui.allocate_ui_with_layout(
                                    Vec2::new(d_w, 0.0),
                                    egui::Layout::top_down(egui::Align::Min),
                                    |ui| {
                                        ui.set_width(d_w);
                                        egui::Frame::none()
                                            .fill(pal.bg_card)
                                            .stroke(Stroke::new(1.0_f32, pal.border_card))
                                            .rounding(Rounding::same(10.0))
                                            .inner_margin(egui::Margin::symmetric(12.0, 9.0))
                                            .show(ui, |ui| {
                                                let iw = (d_w - 26.0).max(110.0);
                                                ui.set_width(iw);
                                                ui.vertical(|ui| {
                                                    ui.horizontal(|ui| {
                                                        ui.label(
                                                            RichText::new(&d.mount)
                                                                .strong()
                                                                .color(pal.text_primary),
                                                        );
                                                        ui.with_layout(
                                                            egui::Layout::right_to_left(
                                                                egui::Align::Center,
                                                            ),
                                                            |ui| {
                                                                ui.label(
                                                                    RichText::new(format!(
                                                                        "{:.1} GB free",
                                                                        d.free_gb
                                                                    ))
                                                                    .size(11.5)
                                                                    .color(if d.free_gb < 15.0 {
                                                                        pal.accent_amber
                                                                    } else {
                                                                        pal.text_secondary
                                                                    }),
                                                                );
                                                            },
                                                        );
                                                    });
                                                    ui.add_space(5.0);
                                                    let pct = d.used_pct() / 100.0;
                                                    let col = if pct > 0.90 {
                                                        pal.accent_red
                                                    } else if pct > 0.78 {
                                                        pal.accent_amber
                                                    } else {
                                                        pal.accent_blue
                                                    };
                                                    draw_progress_bar(
                                                        ui,
                                                        iw,
                                                        6.0,
                                                        pct,
                                                        col,
                                                        pal.bg_surface,
                                                    );
                                                });
                                            });
                                    },
                                );
                            }
                        });
                        ui.add_space(8.0);
                    }
                    ui.add_space(8.0);
                }

                // Recently Played / Quick Launch
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("QUICK LAUNCH & RECENTLY PLAYED")
                            .size(11.0)
                            .strong()
                            .color(pal.text_muted),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.small_button("View All ->").clicked() {
                            self.set_page(NavPage::Library);
                        }
                    });
                });
                ui.add_space(6.0);

                let mut recent: Vec<GameEntry> = self.store.games.clone();
                sort_games(&mut recent, SortBy::LastPlayed);
                recent.truncate(6);
                self.render_game_grid(ui, ctx, &recent, pal, true);
            });
    }

    // -------------------------------------------------------------------------
    // PAGE 2: GAME LIBRARY
    // -------------------------------------------------------------------------
    fn render_library(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, pal: &Palette) {
        let collections = collect_all_collections(&self.store.games);
        let dups = find_duplicates(&self.store.games);
        let missing = find_missing_exes(&self.store.games);

        // Library toolbar
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(7.0, 6.0);
            let search_w = (ui.available_width() * 0.22).clamp(140.0, 220.0);
            ui.add(
                egui::TextEdit::singleline(&mut self.search_query)
                    .hint_text("Search games...")
                    .desired_width(search_w)
                    .margin(egui::Margin::symmetric(8.0, 5.0)),
            );

            for (tab, label) in [
                (FilterTab::All, "All"),
                (FilterTab::Favorites, "Favorites"),
                (FilterTab::PcGame, "PC"),
                (FilterTab::Emulator, "Ports"),
                (FilterTab::Roblox, "Roblox"),
                (FilterTab::Source(GameSource::Steam), "Steam"),
                (FilterTab::Source(GameSource::Epic), "Epic"),
                (FilterTab::Source(GameSource::Gog), "GOG"),
                (FilterTab::Source(GameSource::Xbox), "Xbox"),
                (FilterTab::Source(GameSource::Ubisoft), "Ubisoft"),
            ] {
                let sel = self.filter == tab;
                if ui.add(pill_tab_btn(label, sel, pal)).clicked() {
                    self.filter = tab;
                }
            }
        });

        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(7.0, 6.0);
            // Dynamic collections
            for c in &collections {
                let tab = FilterTab::Collection(c.clone());
                let sel = self.filter == tab;
                if ui.add(pill_tab_btn(&format!("#{c}"), sel, pal)).clicked() {
                    self.filter = tab;
                }
            }

            // Sort selector
            egui::ComboBox::from_id_salt("lib_sort")
                .selected_text(format!("Sort: {}", self.sort_by.label()))
                .show_ui(ui, |ui| {
                    for s in [SortBy::Name, SortBy::Playtime, SortBy::LastPlayed] {
                        ui.selectable_value(&mut self.sort_by, s, s.label());
                    }
                });

            // Density toggle
            let density_label = match self.store.settings.card_density {
                CardDensity::Expanded => "Compact",
                CardDensity::Compact => "Expanded",
            };
            if ui.add(styled_btn(density_label, pal, 0.0, 26.0, false)).clicked() {
                self.store.settings.card_density = match self.store.settings.card_density {
                    CardDensity::Expanded => CardDensity::Compact,
                    CardDensity::Compact => CardDensity::Expanded,
                };
                let _ = save_store(&self.store);
            }

            if ui.add(styled_btn("+ Add Game", pal, 0.0, 26.0, true)).clicked() {
                self.open_add_dialog();
            }
            if ui
                .add(styled_btn(
                    if self.discovery_scanning { "Scanning..." } else { "Rescan All" },
                    pal,
                    0.0,
                    26.0,
                    false,
                ))
                .clicked()
            {
                self.start_background_discovery();
            }
            if ui.add(styled_btn("Export", pal, 0.0, 26.0, false)).clicked() {
                if let Some(dest) = rfd::FileDialog::new()
                    .set_file_name("game_hub_library.json")
                    .add_filter("JSON", &["json"])
                    .save_file()
                {
                    match export_library_json(&self.store, &dest) {
                        Ok(()) => self.set_status(format!("Exported library to {}", dest.display())),
                        Err(e) => self.set_error(e),
                    }
                }
            }
            if ui.add(styled_btn("Import", pal, 0.0, 26.0, false)).clicked() {
                if let Some(src) = rfd::FileDialog::new()
                    .add_filter("JSON", &["json"])
                    .pick_file()
                {
                    match import_library_json(&mut self.store, &src) {
                        Ok(added) => {
                            let _ = save_store(&self.store);
                            self.refresh_gpu_cache();
                            self.set_status(format!("Imported {added} new game(s)"));
                        }
                        Err(e) => self.set_error(e),
                    }
                }
            }
        });

        if !dups.is_empty() || !missing.is_empty() {
            ui.add_space(6.0);
            let mut parts = Vec::new();
            if !dups.is_empty() {
                parts.push(format!("{} duplicate name group(s)", dups.len()));
            }
            if !missing.is_empty() {
                parts.push(format!("{} missing executable(s)", missing.len()));
            }
            alert_banner(
                ui,
                &format!("Library Notice: {}", parts.join(" • ")),
                Color32::from_rgb(120, 53, 15),
                Color32::from_rgb(253, 230, 138),
            );
        }

        ui.add_space(8.0);
        ui.add(egui::Separator::default().spacing(1.0));
        ui.add_space(8.0);

        let query = self.search_query.trim().to_lowercase();
        let mut visible: Vec<GameEntry> = self
            .store
            .games
            .iter()
            .filter(|g| match &self.filter {
                FilterTab::All => true,
                FilterTab::Favorites => g.is_favorite,
                FilterTab::PcGame => g.category == GameCategory::PcGame,
                FilterTab::Emulator => g.category == GameCategory::Emulator,
                FilterTab::Roblox => g.category == GameCategory::Roblox,
                FilterTab::Source(s) => &g.source == s,
                FilterTab::Collection(c) => g.collections.iter().any(|x| x == c),
            })
            .filter(|g| query.is_empty() || g.name.to_lowercase().contains(&query))
            .cloned()
            .collect();
        sort_games(&mut visible, self.sort_by);

        if visible.is_empty() {
            ui.centered_and_justified(|ui| {
                ui.label(
                    RichText::new("No matching games. Try clearing filters or click 'Rescan All'.")
                        .size(14.5)
                        .color(pal.text_secondary),
                );
            });
            return;
        }

        let compact = self.store.settings.card_density == CardDensity::Compact;
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                self.render_game_grid(ui, ctx, &visible, pal, compact);
            });
    }

    fn render_game_grid(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        games: &[GameEntry],
        pal: &Palette,
        compact: bool,
    ) {
        ui.add_space(2.0);
        let scrollbar_reserve = 14.0;
        let avail = (ui.available_width() - scrollbar_reserve).max(240.0);
        let spacing = 14.0;
        let min_card_w = if compact { 236.0 } else { 268.0 };
        let cols = (((avail + spacing) / (min_card_w + spacing)).floor() as usize).max(1);
        let card_w = ((avail - spacing * (cols as f32 - 1.0)) / cols as f32)
            .floor()
            .max(210.0);

        for (row_idx, chunk) in games.chunks(cols).enumerate() {
            if row_idx > 0 {
                ui.add_space(spacing);
            }
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = spacing;
                for game in chunk {
                    self.render_game_card(ui, ctx, game, card_w, pal, compact);
                }
            });
        }
        ui.add_space(10.0);
    }

    fn render_game_card(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        game: &GameEntry,
        card_w: f32,
        pal: &Palette,
        compact: bool,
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

        let margin = if compact { 9.0_f32 } else { 11.0_f32 };
        let border = 1.0_f32;
        let inner_w = (card_w - margin * 2.0 - border * 2.0).max(150.0);
        let banner_h = if compact {
            (inner_w * 0.30).clamp(76.0, 96.0)
        } else {
            (inner_w * 0.38).clamp(100.0, 136.0)
        };

        let card_frame = egui::Frame::none()
            .fill(pal.bg_card)
            .stroke(Stroke::new(
                border,
                if is_running {
                    pal.accent_green
                } else {
                    pal.border_card
                },
            ))
            .rounding(Rounding::same(12.0))
            .inner_margin(egui::Margin::same(margin));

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

                        // Banner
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
                            paint_bottom_scrim(ui, banner_rect, false);
                        } else if let Some(logo) = logo {
                            light_banner = logo.is_light_bg;
                            let bg = logo.tint.unwrap_or_else(|| banner_color(&game.name));
                            ui.painter()
                                .rect_filled(banner_rect, Rounding::same(8.0), bg);
                            paint_bottom_scrim(ui, banner_rect, light_banner);
                            ui.painter().rect_stroke(
                                banner_rect.shrink(0.5),
                                Rounding::same(8.0),
                                Stroke::new(
                                    1.0_f32,
                                    if light_banner {
                                        Color32::from_rgba_unmultiplied(255, 255, 255, 95)
                                    } else {
                                        Color32::from_rgba_unmultiplied(255, 255, 255, 28)
                                    },
                                ),
                            );
                            let max_logo = if logo.width.max(logo.height) <= 48 {
                                (banner_h - 24.0).clamp(40.0, 60.0)
                            } else {
                                (banner_h - 24.0).clamp(50.0, 88.0)
                            };
                            let nw = logo.width.max(1) as f32;
                            let nh = logo.height.max(1) as f32;
                            let sc = (max_logo / nw).min(max_logo / nh);
                            let icon_rect = Rect::from_center_size(
                                banner_rect.center() - Vec2::new(0.0, 5.0),
                                Vec2::new(nw * sc, nh * sc),
                            );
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
                            paint_bottom_scrim(ui, banner_rect, false);
                            let initials: String = game
                                .name
                                .split_whitespace()
                                .take(3)
                                .filter_map(|w| w.chars().next())
                                .collect::<String>()
                                .to_uppercase();
                            ui.painter().text(
                                banner_rect.center() - Vec2::new(0.0, 5.0),
                                egui::Align2::CENTER_CENTER,
                                initials,
                                FontId::proportional(if compact { 26.0 } else { 32.0 }),
                                Color32::from_rgba_unmultiplied(255, 255, 255, 235),
                            );
                        }

                        // Source + Category badge pinned bottom-left
                        ui.painter().text(
                            banner_rect.left_bottom() + Vec2::new(9.0, -7.0),
                            egui::Align2::LEFT_BOTTOM,
                            format!("{} • {}", game.category.label(), game.source.label()),
                            FontId::proportional(10.5),
                            if light_banner {
                                Color32::from_rgba_unmultiplied(15, 23, 42, 225)
                            } else {
                                Color32::from_rgba_unmultiplied(241, 245, 249, 220)
                            },
                        );

                        if is_running {
                            let b = Rect::from_min_size(
                                egui::pos2(banner_rect.right() - 72.0, banner_rect.top() + 7.0),
                                Vec2::new(64.0, 19.0),
                            );
                            ui.painter()
                                .rect_filled(b, Rounding::same(9.0), Color32::from_rgb(21, 128, 61));
                            ui.painter().text(
                                b.center(),
                                egui::Align2::CENTER_CENTER,
                                "● LIVE",
                                FontId::proportional(10.0),
                                Color32::WHITE,
                            );
                        }

                        ui.add_space(if compact { 7.0 } else { 9.0 });

                        // Title + Favorite star
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 4.0;
                            let star_text = if game.is_favorite { "★" } else { "☆" };
                            let star_color = if game.is_favorite {
                                pal.accent_amber
                            } else {
                                pal.text_muted
                            };
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new(star_text).size(14.5).color(star_color),
                                    )
                                    .frame(false),
                                )
                                .on_hover_text("Toggle favorite")
                                .clicked()
                            {
                                if let Some(g) =
                                    self.store.games.iter_mut().find(|x| x.id == game.id)
                                {
                                    g.is_favorite = !g.is_favorite;
                                }
                                let _ = save_store(&self.store);
                            }

                            ui.add(
                                egui::Label::new(
                                    RichText::new(&game.name)
                                        .size(if compact { 14.0 } else { 15.2 })
                                        .strong()
                                        .color(pal.text_primary),
                                )
                                .truncate(),
                            )
                            .on_hover_text(format!("{}\n{}", game.name, game.exe_path));
                        });

                        ui.add_space(3.0);
                        ui.add(
                            egui::Label::new(
                                RichText::new(format!(
                                    "Played: {} • Runs: {} • Last: {}",
                                    format_playtime(game.playtime_seconds),
                                    game.launch_count,
                                    game.last_played_ts
                                        .map(|t| format_timestamp(t).chars().take(10).collect::<String>())
                                        .unwrap_or_else(|| "Never".into())
                                ))
                                .size(11.0)
                                .color(pal.text_secondary),
                            )
                            .truncate(),
                        );

                        ui.add_space(6.0);

                        // Status & Optimize row
                        ui.allocate_ui_with_layout(
                            Vec2::new(inner_w, 22.0),
                            egui::Layout::left_to_right(egui::Align::Center),
                            |ui| {
                                ui.spacing_mut().item_spacing.x = 5.0;
                                if gpu_ok {
                                    small_badge(ui, "dGPU", Color32::from_rgb(22, 101, 52));
                                } else {
                                    let b = egui::Button::new(
                                        RichText::new("Force dGPU").size(10.5).color(Color32::WHITE),
                                    )
                                    .fill(Color32::from_rgb(146, 64, 14))
                                    .rounding(Rounding::same(5.0))
                                    .min_size(Vec2::new(0.0, 19.0));
                                    if ui.add(b).clicked()
                                        && set_nvidia_forced(&game.exe_path).is_ok()
                                    {
                                        self.gpu_forced_cache.insert(game.id.clone(), true);
                                        self.set_status(format!("Forced dGPU for {}", game.name));
                                    }
                                }
                                if !exists {
                                    small_badge(ui, "Missing", Color32::from_rgb(153, 27, 27));
                                }
                                let net_blocked =
                                    *self.net_blocked_cache.get(&game.id).unwrap_or(&false);
                                let net_btn = egui::Button::new(
                                    RichText::new(if net_blocked { "Net: OFF" } else { "Net: ON" })
                                        .size(10.5)
                                        .color(Color32::WHITE),
                                )
                                .fill(if net_blocked {
                                    Color32::from_rgb(153, 27, 27)
                                } else {
                                    Color32::from_rgb(30, 58, 95)
                                })
                                .rounding(Rounding::same(5.0))
                                .min_size(Vec2::new(0.0, 19.0));
                                if ui
                                    .add(net_btn)
                                    .on_hover_text(if net_blocked {
                                        "Internet blocked via Windows Firewall — click to allow (UAC prompt)"
                                    } else {
                                        "Internet allowed — click to block via Windows Firewall (UAC prompt)"
                                    })
                                    .clicked()
                                {
                                    self.toggle_game_internet(game.clone(), !net_blocked);
                                }
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        let ob = egui::Button::new(
                                            RichText::new("Optimize")
                                                .size(10.5)
                                                .color(Color32::from_rgb(199, 210, 254)),
                                        )
                                        .fill(pal.accent_indigo)
                                        .rounding(Rounding::same(5.0))
                                        .min_size(Vec2::new(0.0, 19.0));
                                        if ui.add(ob).clicked() {
                                            self.refresh_diagnostics(Some(&game.id));
                                            self.active_page = NavPage::Performance;
                                        }
                                    },
                                );
                            },
                        );

                        ui.add_space(if compact { 7.0 } else { 9.0 });

                        let play_btn = egui::Button::new(
                            RichText::new(if is_running { "● RUNNING" } else { "▶ PLAY" })
                                .size(if compact { 12.5 } else { 13.5 })
                                .strong()
                                .color(Color32::WHITE),
                        )
                        .fill(if is_running {
                            Color32::from_rgb(21, 128, 61)
                        } else if exists {
                            pal.accent_blue
                        } else {
                            Color32::from_rgb(71, 85, 105)
                        })
                        .min_size(Vec2::new(inner_w, if compact { 30.0 } else { 35.0 }))
                        .rounding(Rounding::same(8.0));

                        if ui.add_enabled(exists && !is_running, play_btn).clicked() {
                            self.launch(ctx, &game.id);
                        }

                        if !compact {
                            ui.add_space(7.0);
                            let btn_gap = 6.0_f32;
                            let btn_w = ((inner_w - btn_gap * 2.0) / 3.0).floor().max(50.0);
                            let btn_h = 25.0_f32;
                            let has_cfg = game.config_path.is_some();

                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = btn_gap;
                                if ui
                                    .add_enabled(
                                        has_cfg,
                                        card_action_btn("Config", btn_w, btn_h, false, pal),
                                    )
                                    .clicked()
                                {
                                    if let Some(cfg) = &game.config_path {
                                        open_file_default(cfg);
                                    }
                                }
                                if ui
                                    .add(card_action_btn("Folder", btn_w, btn_h, false, pal))
                                    .clicked()
                                {
                                    open_path(&game.working_dir);
                                }
                                if ui
                                    .add(card_action_btn("Cover", btn_w, btn_h, false, pal))
                                    .clicked()
                                {
                                    if let Some(img) = rfd::FileDialog::new()
                                        .add_filter("Image", &["png", "jpg", "jpeg", "bmp", "ico"])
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
                                    .add(card_action_btn("Shortcut", btn_w, btn_h, false, pal))
                                    .clicked()
                                {
                                    match create_desktop_shortcut(
                                        &game.name,
                                        &game.exe_path,
                                        &game.working_dir,
                                    ) {
                                        Ok(()) => self.set_status(format!(
                                            "Created Desktop shortcut for {}",
                                            game.name
                                        )),
                                        Err(e) => self.set_error(format!("Shortcut error: {e}")),
                                    }
                                }
                                if ui
                                    .add(card_action_btn("Edit", btn_w, btn_h, false, pal))
                                    .clicked()
                                {
                                    self.edit_modal = Some(EditModal {
                                        editing_id: Some(game.id.clone()),
                                        name: game.name.clone(),
                                        exe_path: game.exe_path.clone(),
                                        working_dir: game.working_dir.clone(),
                                        args: game.args.clone(),
                                        config_path: game.config_path.clone().unwrap_or_default(),
                                        collections_text: game.collections.join(", "),
                                        category: game.category.clone(),
                                        is_favorite: game.is_favorite,
                                    });
                                }
                                if ui
                                    .add(card_action_btn("Remove", btn_w, btn_h, true, pal))
                                    .on_hover_text(
                                        "Removes library entry only — never deletes game files",
                                    )
                                    .clicked()
                                {
                                    self.store.games.retain(|g| g.id != game.id);
                                    let _ = save_store(&self.store);
                                    self.set_status(format!("Removed {} from library", game.name));
                                }
                            });
                        }
                    });
                });
            },
        );
    }

    // -------------------------------------------------------------------------
    // PAGE 3: PERFORMANCE (Graphs + 4 Profiles + Smart Diagnostics)
    // -------------------------------------------------------------------------
    fn render_performance(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, pal: &Palette) {
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.label(
                    RichText::new("Performance & Smart Diagnostics")
                        .size(21.0)
                        .strong()
                        .color(pal.text_primary),
                );
                ui.label(
                    RichText::new("Real-time hardware graphs, reversible profiles, and itemized PC/game checks.")
                        .size(12.2)
                        .color(pal.text_secondary),
                );
                ui.add_space(12.0);

                // Hardware Graphs (2x2 or 1x4 responsive)
                let avail = (ui.available_width() - 12.0).max(260.0);
                let g_cols = if avail >= 660.0 { 2 } else { 1 };
                let gap = 12.0;
                let gw = ((avail - gap * (g_cols as f32 - 1.0)) / g_cols as f32).floor();

                let graphs: [(&str, &VecDeque<Option<f32>>, f32, Color32, String); 4] = [
                    (
                        "GPU Utilization",
                        &self.history.gpu_util,
                        100.0,
                        pal.accent_green,
                        fmt_opt_u32(self.stats.gpu_util_pct, "%"),
                    ),
                    (
                        "GPU Temperature",
                        &self.history.gpu_temp,
                        100.0,
                        pal.accent_amber,
                        fmt_opt_u32(self.stats.gpu_temp_c, "°C"),
                    ),
                    (
                        "CPU Utilization",
                        &self.history.cpu_util,
                        100.0,
                        pal.accent_sky,
                        fmt_opt_f32(self.stats.cpu_usage_pct, 0, "%"),
                    ),
                    (
                        "RAM Usage",
                        &self.history.ram_pct,
                        100.0,
                        pal.accent_blue,
                        fmt_opt_f32(self.stats.ram_usage_pct, 0, "%"),
                    ),
                ];

                for chunk in graphs.chunks(g_cols) {
                    ui.horizontal_top(|ui| {
                        ui.spacing_mut().item_spacing.x = gap;
                        for (title, series, max_v, color, latest) in chunk {
                            draw_sparkline_card(ui, gw, 112.0, title, series, *max_v, *color, latest, pal);
                        }
                    });
                    ui.add_space(gap);
                }

                // Detailed hardware readout strip
                egui::Frame::none()
                    .fill(pal.bg_card)
                    .stroke(Stroke::new(1.0_f32, pal.border_card))
                    .rounding(Rounding::same(10.0))
                    .inner_margin(egui::Margin::symmetric(12.0, 9.0))
                    .show(ui, |ui| {
                        ui.set_width((avail - 26.0).max(200.0));
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = Vec2::new(14.0, 4.0);
                            ui.label(
                                RichText::new(format!(
                                    "Adapter: {} ({})",
                                    if self.stats.gpu_name.is_empty() {
                                        "N/A"
                                    } else {
                                        &self.stats.gpu_name
                                    },
                                    self.stats.gpu_vendor.label()
                                ))
                                .size(11.8)
                                .color(pal.text_primary),
                            );
                            ui.label(
                                RichText::new(format!(
                                    "Clock: {}  •  Power: {} / {}  •  VRAM: {} / {}",
                                    fmt_opt_u32(self.stats.gpu_clock_mhz, " MHz"),
                                    fmt_opt_f32(self.stats.gpu_power_w, 1, "W"),
                                    fmt_opt_f32(self.stats.gpu_power_limit_w, 0, "W"),
                                    fmt_opt_u32(self.stats.gpu_mem_used_mb, " MB"),
                                    fmt_opt_u32(self.stats.gpu_mem_total_mb, " MB"),
                                ))
                                .size(11.5)
                                .color(pal.text_secondary),
                            );
                            if !self.stats.secondary_gpus.is_empty() {
                                ui.label(
                                    RichText::new(format!(
                                        "Other GPU(s): {}",
                                        self.stats.secondary_gpus.join(", ")
                                    ))
                                    .size(11.2)
                                    .color(pal.text_muted),
                                );
                            }
                        });
                    });

                ui.add_space(16.0);

                // Gaming Performance Profiles
                ui.label(
                    RichText::new("GAMING PERFORMANCE PROFILES")
                        .size(11.5)
                        .strong()
                        .color(pal.text_muted),
                );
                ui.add_space(6.0);
                let p_cols = if avail >= 760.0 { 4 } else if avail >= 420.0 { 2 } else { 1 };
                let pw = ((avail - gap * (p_cols as f32 - 1.0)) / p_cols as f32).floor();
                let kinds = [
                    PerformanceProfileKind::Balanced,
                    PerformanceProfileKind::Performance,
                    PerformanceProfileKind::BatterySaver,
                    PerformanceProfileKind::Custom,
                ];
                for chunk in kinds.chunks(p_cols) {
                    ui.horizontal_top(|ui| {
                        ui.spacing_mut().item_spacing.x = gap;
                        for kind in chunk {
                            let spec = spec_for_profile(*kind, &self.store.settings);
                            let active = self.store.settings.active_profile == *kind;
                            egui::Frame::none()
                                .fill(pal.bg_card)
                                .stroke(Stroke::new(
                                    if active { 1.5_f32 } else { 1.0_f32 },
                                    if active { pal.accent_blue } else { pal.border_card },
                                ))
                                .rounding(Rounding::same(10.0))
                                .inner_margin(egui::Margin::same(11.0))
                                .show(ui, |ui| {
                                    let iw = (pw - 24.0).max(140.0);
                                    ui.set_width(iw);
                                    ui.vertical(|ui| {
                                        ui.horizontal(|ui| {
                                            ui.label(
                                                RichText::new(spec.title)
                                                    .size(14.0)
                                                    .strong()
                                                    .color(pal.text_primary),
                                            );
                                            if active {
                                                small_badge(ui, "Active", pal.accent_blue);
                                            }
                                        });
                                        ui.add_space(4.0);
                                        ui.label(
                                            RichText::new(spec.description)
                                                .size(10.8)
                                                .color(pal.text_secondary),
                                        );
                                        ui.add_space(6.0);
                                        ui.label(
                                            RichText::new(format!(
                                                "dGPU: {}  •  Poll: {:.1}s\nRAM warn: {:.1}G  •  Temp: {}°C",
                                                if spec.auto_force_nvidia { "On" } else { "Off" },
                                                spec.poll_interval_ms as f32 / 1000.0,
                                                spec.low_ram_warning_gb,
                                                spec.gpu_temp_warning_c
                                            ))
                                            .size(10.8)
                                            .color(pal.text_muted),
                                        );
                                        ui.add_space(8.0);
                                        if ui
                                            .add(styled_btn(
                                                if active { "Applied" } else { "Apply Profile" },
                                                pal,
                                                iw,
                                                26.0,
                                                !active,
                                            ))
                                            .clicked()
                                            && !active
                                        {
                                            let applied = apply_profile(&mut self.store.settings, *kind);
                                            if let Ok(mut g) = self.poll_interval_ms.lock() {
                                                *g = applied.poll_interval_ms;
                                            }
                                            let _ = save_store(&self.store);
                                            self.refresh_diagnostics(None);
                                            self.set_status(format!("Applied {} profile", applied.title));
                                        }
                                    });
                                });
                        }
                    });
                    ui.add_space(8.0);
                }

                // Custom profile controls & Rollback buttons
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(8.0, 6.0);
                    if self.store.settings.previous_profile_snapshot.is_some()
                        && ui
                            .add(styled_btn("Undo Previous Profile", pal, 0.0, 26.0, false))
                            .clicked()
                    {
                        if let Some(prev) = rollback_previous_profile(&mut self.store.settings) {
                            if let Ok(mut g) = self.poll_interval_ms.lock() {
                                *g = self.store.settings.poll_interval_ms;
                            }
                            let _ = save_store(&self.store);
                            self.set_status(format!("Reverted to {} profile", prev.label()));
                        }
                    }
                    if ui
                        .add(styled_btn("Restore Defaults", pal, 0.0, 26.0, false))
                        .clicked()
                    {
                        restore_default_profile(&mut self.store.settings);
                        if let Ok(mut g) = self.poll_interval_ms.lock() {
                            *g = self.store.settings.poll_interval_ms;
                        }
                        let _ = save_store(&self.store);
                        self.set_status("Restored default Balanced profile");
                    }
                });

                if self.store.settings.active_profile == PerformanceProfileKind::Custom {
                    ui.add_space(8.0);
                    egui::Frame::none()
                        .fill(pal.bg_card)
                        .stroke(Stroke::new(1.0_f32, pal.border_card))
                        .rounding(Rounding::same(10.0))
                        .inner_margin(egui::Margin::same(12.0))
                        .show(ui, |ui| {
                            ui.set_width((avail - 26.0).max(200.0));
                            ui.label(
                                RichText::new("Custom Profile Controls")
                                    .strong()
                                    .color(pal.text_primary),
                            );
                            ui.add_space(6.0);
                            let mut changed = false;
                            changed |= ui
                                .checkbox(
                                    &mut self.store.settings.custom_profile.force_dedicated_gpu,
                                    "Force dedicated GPU on launch",
                                )
                                .changed();
                            changed |= ui
                                .checkbox(
                                    &mut self.store.settings.custom_profile.minimize_on_launch,
                                    "Minimize Game Hub when launching a game",
                                )
                                .changed();
                            changed |= ui
                                .checkbox(
                                    &mut self.store.settings.custom_profile.auto_backup_configs,
                                    "Always back up config files before modifying",
                                )
                                .changed();
                            changed |= ui
                                .add(
                                    egui::Slider::new(
                                        &mut self.store.settings.custom_profile.poll_interval_ms,
                                        1000..=10000,
                                    )
                                    .text("Poll interval (ms)"),
                                )
                                .changed();
                            changed |= ui
                                .add(
                                    egui::Slider::new(
                                        &mut self.store.settings.custom_profile.low_ram_warning_gb,
                                        1.5..=8.0,
                                    )
                                    .text("Low RAM warning (GB)"),
                                )
                                .changed();
                            changed |= ui
                                .add(
                                    egui::Slider::new(
                                        &mut self.store.settings.custom_profile.gpu_temp_warning_c,
                                        70..=92,
                                    )
                                    .text("GPU Temp warning (°C)"),
                                )
                                .changed();
                            if changed {
                                apply_profile(&mut self.store.settings, PerformanceProfileKind::Custom);
                                if let Ok(mut g) = self.poll_interval_ms.lock() {
                                    *g = self.store.settings.poll_interval_ms;
                                }
                                let _ = save_store(&self.store);
                            }
                        });
                }

                ui.add_space(18.0);

                // Smart Gaming Diagnostics
                let Some(report) = self.optimizer_report.clone() else {
                    self.refresh_diagnostics(None);
                    return;
                };

                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(8.0, 6.0);
                    let sc_col = score_color(report.score, pal);
                    ui.label(
                        RichText::new("SMART GAMING DIAGNOSTICS")
                            .size(11.5)
                            .strong()
                            .color(pal.text_muted),
                    );
                    small_badge(ui, &format!("Health {}/100", report.score), sc_col);
                    if ui.add(styled_btn("Re-scan", pal, 0.0, 26.0, false)).clicked() {
                        self.refresh_diagnostics(report.focus_game_id.as_deref());
                    }
                    if report.focus_game_id.is_some()
                        && ui.add(styled_btn("Show All Games", pal, 0.0, 26.0, false)).clicked()
                    {
                        self.refresh_diagnostics(None);
                    }
                    if ui
                        .add(styled_btn("Copy for Antigravity", pal, 0.0, 26.0, true))
                        .clicked()
                    {
                        let p = build_antigravity_prompt(&report, &self.store, &self.stats);
                        ctx.copy_text(p);
                        self.set_status("Copied diagnostics snapshot to clipboard!");
                    }
                });
                ui.add_space(8.0);

                // Itemized Health Score Deductions
                if !report.deductions.is_empty() {
                    egui::Frame::none()
                        .fill(pal.bg_card)
                        .stroke(Stroke::new(1.0_f32, pal.border_card))
                        .rounding(Rounding::same(10.0))
                        .inner_margin(egui::Margin::same(11.0))
                        .show(ui, |ui| {
                            ui.set_width((avail - 24.0).max(200.0));
                            ui.label(
                                RichText::new("SCORE DEDUCTIONS (EXPLAINED)")
                                    .size(10.5)
                                    .strong()
                                    .color(pal.text_muted),
                            );
                            ui.add_space(4.0);
                            for d in &report.deductions {
                                let col = severity_color(d.severity, pal);
                                ui.label(
                                    RichText::new(format!("•  -{} pts — {}", d.points, d.reason))
                                        .size(11.8)
                                        .color(col),
                                );
                            }
                        });
                    ui.add_space(8.0);
                }

                let mut pending_fix: Option<FixAction> = None;
                for f in &report.pc_findings {
                    if let Some(a) = render_finding_row(ui, f, avail, pal) {
                        pending_fix = Some(a);
                    }
                    ui.add_space(5.0);
                }

                for (_gid, gname, findings) in &report.game_findings {
                    ui.add_space(8.0);
                    ui.label(
                        RichText::new(gname.to_uppercase())
                            .size(11.0)
                            .strong()
                            .color(pal.text_muted),
                    );
                    ui.add_space(4.0);
                    for f in findings {
                        if let Some(a) = render_finding_row(ui, f, avail, pal) {
                            pending_fix = Some(a);
                        }
                        ui.add_space(5.0);
                    }
                }

                if let Some(act) = pending_fix {
                    match apply_fix(&act, self.store.settings.max_backups_per_file) {
                        Ok(msg) => {
                            self.set_status(msg);
                            self.refresh_gpu_cache();
                            self.refresh_diagnostics(report.focus_game_id.as_deref());
                        }
                        Err(e) => self.set_error(format!("Fix failed: {e}")),
                    }
                }
            });
    }

    // -------------------------------------------------------------------------
    // PAGE 4: STATISTICS (SQLite Session Reports)
    // -------------------------------------------------------------------------
    fn render_statistics(&mut self, ui: &mut egui::Ui, pal: &Palette) {
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.label(
                            RichText::new("Gaming Statistics")
                                .size(21.0)
                                .strong()
                                .color(pal.text_primary),
                        );
                        ui.label(
                            RichText::new("SQLite session history. FPS/frametime are omitted unless captured by an external hook.")
                                .size(12.0)
                                .color(pal.text_secondary),
                        );
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.add(styled_btn("Refresh DB", pal, 0.0, 28.0, false)).clicked() {
                            self.reload_db_caches();
                            self.set_status("Reloaded session statistics");
                        }
                    });
                });
                ui.add_space(12.0);

                // Last session report highlight
                if let Some(rep) = &self.last_session_report {
                    egui::Frame::none()
                        .fill(pal.bg_card)
                        .stroke(Stroke::new(1.5_f32, pal.accent_blue))
                        .rounding(Rounding::same(10.0))
                        .inner_margin(egui::Margin::same(12.0))
                        .show(ui, |ui| {
                            ui.set_width((ui.available_width() - 26.0).max(200.0));
                            ui.label(
                                RichText::new(format!("LAST SESSION REPORT — {}", rep.game_name))
                                    .size(11.5)
                                    .strong()
                                    .color(pal.accent_blue),
                            );
                            ui.add_space(4.0);
                            ui.label(
                                RichText::new(format!(
                                    "Duration: {}  •  Avg GPU: {}  •  Max Temp: {}  •  Avg CPU: {}  •  Max RAM: {}  •  Avg Power: {}  •  Exit: {}",
                                    format_playtime(rep.duration_secs),
                                    fmt_opt_f32(rep.avg_gpu_util, 0, "%"),
                                    fmt_opt_u32(rep.max_gpu_temp, "°C"),
                                    fmt_opt_f32(rep.avg_cpu_util, 0, "%"),
                                    fmt_opt_f32(rep.max_ram_used_gb, 1, " GB"),
                                    fmt_opt_f32(rep.avg_gpu_power_w, 1, "W"),
                                    rep.exit_status,
                                ))
                                .size(12.0)
                                .color(pal.text_primary),
                            );
                            for w in &rep.warnings {
                                ui.label(RichText::new(format!("⚠ {w}")).size(11.2).color(pal.accent_amber));
                            }
                        });
                    ui.add_space(12.0);
                }

                // KPI Cards
                let avail = (ui.available_width() - 12.0).max(260.0);
                let cols = if avail >= 760.0 { 4 } else if avail >= 420.0 { 2 } else { 1 };
                let gap = 12.0;
                let kw = ((avail - gap * (cols as f32 - 1.0)) / cols as f32).floor();
                let s = &self.stats_summary;
                let cards = [
                    ("TOTAL PLAYTIME", format_playtime(s.total_seconds), format!("{} session(s)", s.session_count), pal.accent_blue),
                    ("LAST 24 HOURS", format_playtime(s.today_seconds), "Daily tracked".into(), pal.accent_green),
                    ("LAST 7 DAYS", format_playtime(s.week_seconds), "Weekly tracked".into(), pal.accent_sky),
                    ("AVG SESSION", format_playtime(s.avg_session_seconds), format!("30d: {}", format_playtime(s.month_seconds)), pal.accent_indigo),
                ];
                for chunk in cards.chunks(cols) {
                    ui.horizontal_top(|ui| {
                        ui.spacing_mut().item_spacing.x = gap;
                        for (t, v, sub, col) in chunk {
                            kpi_card(ui, kw, t, v, sub, *col, pal);
                        }
                    });
                    ui.add_space(gap);
                }

                // Most Played bar ranking
                ui.label(
                    RichText::new("MOST PLAYED GAMES")
                        .size(11.0)
                        .strong()
                        .color(pal.text_muted),
                );
                ui.add_space(6.0);
                if s.most_played.is_empty() {
                    ui.label(
                        RichText::new("No sessions recorded yet — launch a game from Game Hub to start tracking.")
                            .size(12.0)
                            .color(pal.text_secondary),
                    );
                } else {
                    let max_sec = s.most_played.first().map(|x| x.1).unwrap_or(1).max(1) as f32;
                    for (name, secs, cnt) in s.most_played.iter().take(8) {
                        egui::Frame::none()
                            .fill(pal.bg_card)
                            .stroke(Stroke::new(1.0_f32, pal.border_card))
                            .rounding(Rounding::same(8.0))
                            .inner_margin(egui::Margin::symmetric(12.0, 7.0))
                            .show(ui, |ui| {
                                let iw = (avail - 26.0).max(180.0);
                                ui.set_width(iw);
                                ui.horizontal(|ui| {
                                    ui.label(RichText::new(name).strong().color(pal.text_primary));
                                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                        ui.label(
                                            RichText::new(format!("{} ({cnt} sessions)", format_playtime(*secs)))
                                                .size(11.5)
                                                .color(pal.text_secondary),
                                        );
                                    });
                                });
                                ui.add_space(4.0);
                                draw_progress_bar(ui, iw, 5.0, *secs as f32 / max_sec, pal.accent_blue, pal.bg_surface);
                            });
                        ui.add_space(5.0);
                    }
                }

                ui.add_space(12.0);
                ui.label(
                    RichText::new("SESSION HISTORY")
                        .size(11.0)
                        .strong()
                        .color(pal.text_muted),
                );
                ui.add_space(6.0);
                for rec in self.sessions_cache.iter().take(30) {
                    egui::Frame::none()
                        .fill(pal.bg_card)
                        .stroke(Stroke::new(1.0_f32, pal.border_card))
                        .rounding(Rounding::same(8.0))
                        .inner_margin(egui::Margin::symmetric(12.0, 8.0))
                        .show(ui, |ui| {
                            ui.set_width((avail - 26.0).max(200.0));
                            ui.horizontal_wrapped(|ui| {
                                ui.label(RichText::new(&rec.game_name).strong().color(pal.text_primary));
                                ui.label(RichText::new(format_timestamp(rec.started_at)).size(11.2).color(pal.text_muted));
                                let badge_col = match rec.exit_status.as_str() {
                                    "normal" => pal.accent_green,
                                    "crash_suspected" => pal.accent_red,
                                    _ => pal.accent_amber,
                                };
                                small_badge(ui, &rec.exit_status, badge_col);
                            });
                            ui.label(
                                RichText::new(format!(
                                    "Duration: {}  •  Avg GPU: {}  •  Max Temp: {}  •  Avg CPU: {}  •  Max RAM: {}  •  Avg Power: {}",
                                    format_playtime(rec.duration_secs),
                                    fmt_opt_f32(rec.avg_gpu_util, 0, "%"),
                                    fmt_opt_u32(rec.max_gpu_temp, "°C"),
                                    fmt_opt_f32(rec.avg_cpu_util, 0, "%"),
                                    fmt_opt_f32(rec.max_ram_used_gb, 1, " GB"),
                                    fmt_opt_f32(rec.avg_gpu_power_w, 1, "W"),
                                ))
                                .size(11.2)
                                .color(pal.text_secondary),
                            );
                        });
                    ui.add_space(5.0);
                }
            });
    }

    // -------------------------------------------------------------------------
    // PAGE 5: TOOLS (Config Manager, RAM Manager, Storage Analyzer, Crash History)
    // -------------------------------------------------------------------------
    fn render_tools(&mut self, ui: &mut egui::Ui, pal: &Palette) {
        ui.label(
            RichText::new("Tools & Utilities")
                .size(21.0)
                .strong()
                .color(pal.text_primary),
        );
        ui.add_space(8.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(7.0, 6.0);
            for (tab, label) in [
                (ToolsTab::ConfigManager, "Config Manager"),
                (ToolsTab::RamManager, "RAM Manager"),
                (ToolsTab::StorageAnalyzer, "Storage Analyzer"),
                (ToolsTab::CrashHistory, "Crash History"),
            ] {
                let sel = self.tools_tab == tab;
                if ui.add(pill_tab_btn(label, sel, pal)).clicked() {
                    self.tools_tab = tab;
                    match tab {
                        ToolsTab::ConfigManager => self.refresh_config_selection(),
                        ToolsTab::RamManager => self.ram_apps_cache = scan_top_ram_apps(),
                        ToolsTab::StorageAnalyzer if self.storage_cache.is_empty() && !self.storage_scanning => {
                            self.start_storage_scan();
                        }
                        ToolsTab::CrashHistory => self.reload_db_caches(),
                        _ => {}
                    }
                }
            }
        });
        ui.add_space(8.0);
        ui.add(egui::Separator::default().spacing(1.0));
        ui.add_space(10.0);

        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| match self.tools_tab {
                ToolsTab::ConfigManager => self.render_config_manager(ui, pal),
                ToolsTab::RamManager => self.render_ram_manager(ui, pal),
                ToolsTab::StorageAnalyzer => self.render_storage_analyzer(ui, pal),
                ToolsTab::CrashHistory => self.render_crash_history(ui, pal),
            });
    }

    fn render_config_manager(&mut self, ui: &mut egui::Ui, pal: &Palette) {
        let games = self.store.games.clone();
        if games.is_empty() {
            ui.label(RichText::new("Add a game first to manage configs.").color(pal.text_secondary));
            return;
        }
        let selected_name = self
            .selected_config_game_id
            .as_deref()
            .and_then(|id| games.iter().find(|g| g.id == id))
            .map(|g| g.name.as_str())
            .unwrap_or("Select game...");

        let mut changed_game = false;
        egui::ComboBox::from_id_salt("cfg_game_pick")
            .selected_text(format!("Game: {selected_name}"))
            .show_ui(ui, |ui| {
                for g in &games {
                    if ui
                        .selectable_value(&mut self.selected_config_game_id, Some(g.id.clone()), &g.name)
                        .clicked()
                    {
                        changed_game = true;
                    }
                }
            });
        if changed_game {
            self.selected_config_path = None;
            self.diff_preview = None;
            self.refresh_config_selection();
        }

        let Some(gid) = self.selected_config_game_id.clone() else {
            return;
        };
        let Some(game) = games.iter().find(|g| g.id == gid) else {
            return;
        };

        ui.add_space(8.0);
        let detected = detect_configs_for_game(game);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
            for p in &detected {
                let lbl = p
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_else(|| p.display().to_string());
                let sel = self.selected_config_path.as_ref() == Some(p);
                if ui.add(pill_tab_btn(&lbl, sel, pal)).clicked() {
                    self.selected_config_path = Some(p.clone());
                    self.diff_preview = None;
                }
            }
            if ui.add(styled_btn("Browse Config...", pal, 0.0, 26.0, false)).clicked() {
                if let Some(f) = rfd::FileDialog::new()
                    .add_filter("Config", &["ini", "xml", "cfg", "json", "txt"])
                    .pick_file()
                {
                    self.selected_config_path = Some(f.clone());
                    if let Some(mg) = self.store.games.iter_mut().find(|x| x.id == gid) {
                        mg.config_path = Some(f.to_string_lossy().to_string());
                        let _ = save_store(&self.store);
                    }
                }
            }
        });

        ui.add_space(8.0);
        if let Some(cfg_path) = self.selected_config_path.clone() {
            ui.label(
                RichText::new(format!("Active file: {}", cfg_path.display()))
                    .size(11.5)
                    .color(pal.text_secondary),
            );
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(8.0, 6.0);
                if ui.add(styled_btn("Create Backup", pal, 0.0, 28.0, true)).clicked() {
                    match create_backup(&gid, &cfg_path, self.store.settings.max_backups_per_file) {
                        Ok(dest) => {
                            self.config_backups = list_backups(&gid);
                            self.set_status(format!(
                                "Backup saved: {}",
                                dest.file_name().unwrap_or_default().to_string_lossy()
                            ));
                        }
                        Err(e) => self.set_error(e),
                    }
                }
                if ui.add(styled_btn("Open in Editor", pal, 0.0, 28.0, false)).clicked() {
                    open_file_default(&cfg_path.to_string_lossy());
                }
                ui.add(
                    egui::TextEdit::singleline(&mut self.new_profile_name)
                        .hint_text("Profile name...")
                        .desired_width(140.0),
                );
                if ui.add(styled_btn("Save Profile", pal, 0.0, 28.0, false)).clicked() {
                    match save_config_profile(&gid, &self.new_profile_name, &cfg_path) {
                        Ok(_) => {
                            self.new_profile_name.clear();
                            self.config_profiles = list_config_profiles(&gid);
                            self.set_status("Saved config profile");
                        }
                        Err(e) => self.set_error(e),
                    }
                }
            });

            // Saved Profiles
            if !self.config_profiles.is_empty() {
                ui.add_space(12.0);
                ui.label(RichText::new("SAVED PROFILES").size(11.0).strong().color(pal.text_muted));
                ui.add_space(4.0);
                for prof in self.config_profiles.clone() {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(&prof.name).color(pal.text_primary));
                        if ui.small_button("Apply").clicked() {
                            match apply_config_profile(&gid, &prof.path, &cfg_path) {
                                Ok(()) => {
                                    self.config_backups = list_backups(&gid);
                                    self.set_status(format!("Applied profile '{}' (previous backed up)", prof.name));
                                }
                                Err(e) => self.set_error(e),
                            }
                        }
                        if ui.small_button("Diff").clicked() {
                            if let (Ok(cur), Ok(old)) =
                                (fs::read_to_string(&cfg_path), fs::read_to_string(&prof.path))
                            {
                                self.diff_preview = Some((prof.name.clone(), diff_lines(&cur, &old)));
                            }
                        }
                    });
                }
            }

            // Timestamped Backups
            ui.add_space(12.0);
            ui.label(RichText::new("TIMESTAMPED BACKUPS").size(11.0).strong().color(pal.text_muted));
            ui.add_space(4.0);
            if self.config_backups.is_empty() {
                ui.label(RichText::new("No backups yet for this game.").size(11.8).color(pal.text_secondary));
            } else {
                for bk in self.config_backups.clone() {
                    egui::Frame::none()
                        .fill(pal.bg_card)
                        .stroke(Stroke::new(1.0_f32, pal.border_card))
                        .rounding(Rounding::same(8.0))
                        .inner_margin(egui::Margin::symmetric(10.0, 7.0))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(format!(
                                        "{}  •  {}  ({})",
                                        bk.original_name,
                                        bk.created_at_label,
                                        format_bytes(bk.size_bytes)
                                    ))
                                    .size(11.8)
                                    .color(pal.text_primary),
                                );
                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    if ui.small_button("Restore").clicked() {
                                        match restore_backup(&gid, &bk.path, &cfg_path) {
                                            Ok(()) => {
                                                self.config_backups = list_backups(&gid);
                                                self.set_status(format!("Restored {} (current backed up first)", bk.created_at_label));
                                            }
                                            Err(e) => self.set_error(e),
                                        }
                                    }
                                    if ui.small_button("Diff").clicked() {
                                        if let (Ok(cur), Ok(old)) =
                                            (fs::read_to_string(&cfg_path), fs::read_to_string(&bk.path))
                                        {
                                            self.diff_preview =
                                                Some((bk.created_at_label.clone(), diff_lines(&old, &cur)));
                                        }
                                    }
                                });
                            });
                        });
                    ui.add_space(4.0);
                }
            }

            if let Some((label, lines)) = &self.diff_preview {
                ui.add_space(10.0);
                egui::Frame::none()
                    .fill(pal.bg_surface)
                    .stroke(Stroke::new(1.0_f32, pal.border_card))
                    .rounding(Rounding::same(8.0))
                    .inner_margin(egui::Margin::same(10.0))
                    .show(ui, |ui| {
                        ui.label(
                            RichText::new(format!("DIFF VS {label} ({} changed line(s))", lines.len()))
                                .size(11.0)
                                .strong()
                                .color(pal.text_primary),
                        );
                        if lines.is_empty() {
                            ui.label(RichText::new("Files are identical.").size(11.5).color(pal.accent_green));
                        } else {
                            for (sign, text) in lines.iter().take(40) {
                                let col = if *sign == '+' { pal.accent_green } else { pal.accent_red };
                                ui.label(
                                    RichText::new(format!("{sign} {text}"))
                                        .monospace()
                                        .size(11.0)
                                        .color(col),
                                );
                            }
                        }
                    });
            }
        } else {
            ui.label(RichText::new("No config file selected. Click 'Browse Config...' to add one.").color(pal.text_secondary));
        }
    }

    fn render_ram_manager(&mut self, ui: &mut egui::Ui, pal: &Palette) {
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(format!(
                    "Free RAM: {} / {} ({} used) — System processes are protected.",
                    fmt_opt_f32(self.stats.ram_free_gb, 1, " GB"),
                    fmt_opt_f32(self.stats.ram_total_gb, 1, " GB"),
                    fmt_opt_f32(self.stats.ram_usage_pct, 0, "%"),
                ))
                .size(12.2)
                .color(pal.text_secondary),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.add(styled_btn("Refresh", pal, 0.0, 26.0, false)).clicked() {
                    self.ram_apps_cache = scan_top_ram_apps();
                }
            });
        });
        ui.add_space(8.0);
        if self.ram_apps_cache.is_empty() {
            self.ram_apps_cache = scan_top_ram_apps();
        }
        let mut kill_target = None;
        for app in &self.ram_apps_cache {
            egui::Frame::none()
                .fill(pal.bg_card)
                .stroke(Stroke::new(1.0_f32, pal.border_card))
                .rounding(Rounding::same(8.0))
                .inner_margin(egui::Margin::symmetric(12.0, 8.0))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(&app.name).strong().color(pal.text_primary));
                        ui.label(RichText::new(format!("{} MB", app.ram_mb)).color(pal.accent_amber));
                        ui.label(RichText::new(format!("PID {}", app.pid)).size(11.0).color(pal.text_muted));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui
                                .add(card_action_btn("Close", 62.0, 24.0, true, pal))
                                .clicked()
                            {
                                kill_target = Some((app.pid, app.name.clone()));
                            }
                        });
                    });
                });
            ui.add_space(5.0);
        }
        if let Some((pid, name)) = kill_target {
            match apply_fix(
                &FixAction::KillProcess { pid, name },
                self.store.settings.max_backups_per_file,
            ) {
                Ok(msg) => self.set_status(msg),
                Err(e) => self.set_error(e),
            }
            self.ram_apps_cache = scan_top_ram_apps();
        }
    }

    fn render_storage_analyzer(&mut self, ui: &mut egui::Ui, pal: &Palette) {
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("Read-only game installation size scanner — never deletes files.")
                    .size(12.0)
                    .color(pal.text_secondary),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .add(styled_btn(
                        if self.storage_scanning { "Scanning..." } else { "Scan Storage" },
                        pal,
                        0.0,
                        26.0,
                        true,
                    ))
                    .clicked()
                {
                    self.start_storage_scan();
                }
            });
        });
        ui.add_space(10.0);

        if self.storage_scanning {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("Calculating folder sizes in background...");
            });
            return;
        }
        if self.storage_cache.is_empty() {
            ui.label(RichText::new("Click 'Scan Storage' to calculate game sizes.").color(pal.text_secondary));
            return;
        }

        let total_bytes: u64 = self.storage_cache.iter().map(|i| i.size_bytes).sum();
        let max_bytes = self.storage_cache.first().map(|i| i.size_bytes).unwrap_or(1).max(1);
        ui.label(
            RichText::new(format!("Total Library Size: {}", format_bytes(total_bytes)))
                .size(14.0)
                .strong()
                .color(pal.text_primary),
        );
        ui.add_space(8.0);

        let avail = (ui.available_width() - 26.0).max(200.0);
        for item in &self.storage_cache {
            egui::Frame::none()
                .fill(pal.bg_card)
                .stroke(Stroke::new(1.0_f32, pal.border_card))
                .rounding(Rounding::same(8.0))
                .inner_margin(egui::Margin::symmetric(12.0, 8.0))
                .show(ui, |ui| {
                    ui.set_width(avail);
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(&item.game_name).strong().color(pal.text_primary));
                        if item.missing {
                            small_badge(ui, "Missing Folder", pal.accent_red);
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if !item.missing && ui.small_button("Open Folder").clicked() {
                                open_path(&item.dir_path);
                            }
                            ui.label(
                                RichText::new(if item.missing {
                                    "N/A".into()
                                } else {
                                    format!("{} ({:.2} GB)", format_bytes(item.size_bytes), item.size_gb())
                                })
                                .size(11.8)
                                .color(pal.text_secondary),
                            );
                        });
                    });
                    ui.label(RichText::new(&item.dir_path).size(10.8).color(pal.text_muted));
                    ui.add_space(4.0);
                    draw_progress_bar(
                        ui,
                        avail,
                        5.0,
                        item.size_bytes as f32 / max_bytes as f32,
                        pal.accent_blue,
                        pal.bg_surface,
                    );
                });
            ui.add_space(5.0);
        }
    }

    fn render_crash_history(&mut self, ui: &mut egui::Ui, pal: &Palette) {
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("Real detected crashes & Windows Event Log (Event ID 1000 / 1002).")
                    .size(12.0)
                    .color(pal.text_secondary),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .add(styled_btn("Scan Event Log", pal, 0.0, 26.0, true))
                    .clicked()
                {
                    match scan_windows_crash_events(&self.store.games) {
                        Ok(added) => {
                            self.reload_db_caches();
                            self.set_status(format!("Scanned Event Log (+{added} new crash record(s))"));
                        }
                        Err(e) => self.set_error(e),
                    }
                }
            });
        });
        ui.add_space(10.0);

        if self.crashes_cache.is_empty() {
            ui.label(
                RichText::new("No crashes recorded. Normal game exits are never logged as crashes.")
                    .color(pal.accent_green),
            );
            return;
        }

        let avail = (ui.available_width() - 26.0).max(200.0);
        for rec in &self.crashes_cache {
            egui::Frame::none()
                .fill(pal.bg_card)
                .stroke(Stroke::new(1.0_f32, Color32::from_rgb(127, 29, 29)))
                .rounding(Rounding::same(8.0))
                .inner_margin(egui::Margin::same(11.0))
                .show(ui, |ui| {
                    ui.set_width(avail);
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new(&rec.game_name).strong().color(pal.text_primary));
                        small_badge(ui, &rec.summary, pal.accent_red);
                        ui.label(
                            RichText::new(format!("{} • {}", format_timestamp(rec.occurred_at), rec.source))
                                .size(11.0)
                                .color(pal.text_muted),
                        );
                    });
                    ui.label(RichText::new(&rec.details).size(11.0).color(pal.text_secondary));
                    for tip in troubleshooting_tips_for_crash(rec) {
                        ui.label(RichText::new(format!("Tip: {tip}")).size(10.8).color(pal.accent_amber));
                    }
                    if let Some(lp) = &rec.log_path {
                        if Path::new(lp).is_file() && ui.small_button("Open Log / Config").clicked() {
                            open_file_default(lp);
                        }
                    }
                });
            ui.add_space(6.0);
        }
    }

    // -------------------------------------------------------------------------
    // PAGE 6: SETTINGS
    // -------------------------------------------------------------------------
    fn render_settings(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, pal: &Palette) {
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.label(
                    RichText::new("Settings")
                        .size(21.0)
                        .strong()
                        .color(pal.text_primary),
                );
                ui.add_space(10.0);

                let mut changed = false;

                // Appearance
                settings_section(ui, "APPEARANCE", pal, |ui| {
                    ui.horizontal(|ui| {
                        ui.label("Theme:");
                        if ui.selectable_value(&mut self.store.settings.theme, AppTheme::Dark, "Dark").changed() {
                            apply_theme(ctx, AppTheme::Dark);
                            changed = true;
                        }
                        if ui.selectable_value(&mut self.store.settings.theme, AppTheme::Light, "Light").changed() {
                            apply_theme(ctx, AppTheme::Light);
                            changed = true;
                        }
                    });
                    ui.horizontal(|ui| {
                        ui.label("Default Card Density:");
                        changed |= ui
                            .selectable_value(&mut self.store.settings.card_density, CardDensity::Expanded, "Expanded")
                            .changed();
                        changed |= ui
                            .selectable_value(&mut self.store.settings.card_density, CardDensity::Compact, "Compact")
                            .changed();
                    });
                });
                ui.add_space(10.0);

                // Monitoring & Startup
                settings_section(ui, "MONITORING & STARTUP", pal, |ui| {
                    if ui
                        .add(
                            egui::Slider::new(&mut self.store.settings.poll_interval_ms, 1000..=10000)
                                .text("Hardware polling interval (ms)"),
                        )
                        .changed()
                    {
                        if let Ok(mut g) = self.poll_interval_ms.lock() {
                            *g = self.store.settings.poll_interval_ms;
                        }
                        changed = true;
                    }
                    changed |= ui
                        .checkbox(
                            &mut self.store.settings.open_maximized,
                            "Open Game Hub maximized (full screen window)",
                        )
                        .changed();
                    changed |= ui
                        .checkbox(
                            &mut self.store.settings.hide_and_restore_on_game,
                            "Hide Game Hub when game runs & auto-reopen when game closes",
                        )
                        .changed();
                    changed |= ui
                        .checkbox(&mut self.store.settings.auto_force_nvidia, "Auto-force dedicated GPU on launch")
                        .changed();
                    changed |= ui
                        .checkbox(&mut self.store.settings.minimize_on_launch, "Minimize Game Hub when launching a game")
                        .changed();
                    changed |= ui
                        .checkbox(&mut self.store.settings.auto_scan_on_start, "Auto-scan game stores on startup")
                        .changed();
                    changed |= ui
                        .checkbox(&mut self.store.settings.launch_minimized, "Start Game Hub minimized")
                        .changed();
                });
                ui.add_space(10.0);

                // Backups
                settings_section(ui, "BACKUPS & SAFEGUARDS", pal, |ui| {
                    changed |= ui
                        .checkbox(&mut self.store.settings.auto_backup_configs, "Create timestamped backups before config changes")
                        .changed();
                    changed |= ui
                        .add(
                            egui::Slider::new(&mut self.store.settings.max_backups_per_file, 3..=30)
                                .text("Max backups kept per file"),
                        )
                        .changed();
                });
                ui.add_space(10.0);

                // Custom Scan Folders
                settings_section(ui, "GAME SCANNING DIRECTORIES", pal, |ui| {
                    let mut remove_idx = None;
                    for (i, d) in self.store.settings.scan_dirs.iter().enumerate() {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(d).size(11.8).color(pal.text_primary));
                            if ui.small_button("Remove").clicked() {
                                remove_idx = Some(i);
                            }
                        });
                    }
                    if let Some(i) = remove_idx {
                        self.store.settings.scan_dirs.remove(i);
                        changed = true;
                    }
                    if ui.add(styled_btn("+ Add Folder", pal, 0.0, 26.0, false)).clicked() {
                        if let Some(folder) = rfd::FileDialog::new().pick_folder() {
                            let s = folder.to_string_lossy().to_string();
                            if !self.store.settings.scan_dirs.iter().any(|x| x.eq_ignore_ascii_case(&s)) {
                                self.store.settings.scan_dirs.push(s);
                                changed = true;
                            }
                        }
                    }
                });
                ui.add_space(10.0);

                // Data Management
                settings_section(ui, "DATA MANAGEMENT", pal, |ui| {
                    let db_bytes = fs::metadata(stats_db_path()).map(|m| m.len()).unwrap_or(0);
                    ui.label(
                        RichText::new(format!(
                            "Data folder: {}\nSQLite stats.db size: {}",
                            app_data_dir().display(),
                            format_bytes(db_bytes)
                        ))
                        .size(11.5)
                        .color(pal.text_secondary),
                    );
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        if ui.add(styled_btn("Open Data Folder", pal, 0.0, 26.0, false)).clicked() {
                            open_path(&app_data_dir().to_string_lossy());
                        }
                    });
                });

                if changed {
                    let _ = save_store(&self.store);
                    self.set_status("Settings saved");
                }
            });
    }

    fn render_edit_modal(&mut self, ctx: &egui::Context, pal: &Palette) {
        let Some(mut modal) = self.edit_modal.take() else {
            return;
        };
        let mut keep_open = true;
        let mut save_clicked = false;
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            keep_open = false;
        }
        let modal_w = (ctx.screen_rect().width() - 40.0).clamp(320.0, 480.0);
        let label_w = 96.0;
        let input_w = (modal_w - label_w - 42.0).max(160.0);

        egui::Window::new(if modal.editing_id.is_some() { "Edit Game" } else { "Add Game" })
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .fixed_size(Vec2::new(modal_w, 0.0))
            .show(ctx, |ui| {
                egui::Grid::new("edit_grid_v2")
                    .num_columns(2)
                    .spacing([10.0, 8.0])
                    .show(ui, |ui| {
                        ui.label("Name:");
                        ui.add_sized([input_w, 24.0], egui::TextEdit::singleline(&mut modal.name));
                        ui.end_row();
                        ui.label("Executable:");
                        ui.horizontal(|ui| {
                            ui.add_sized([(input_w - 38.0).max(100.0), 24.0], egui::TextEdit::singleline(&mut modal.exe_path));
                            if ui.button("...").clicked() {
                                if let Some(f) = rfd::FileDialog::new().add_filter("Executable", &["exe"]).pick_file() {
                                    modal.exe_path = f.to_string_lossy().to_string();
                                }
                            }
                        });
                        ui.end_row();
                        ui.label("Working Dir:");
                        ui.add_sized([input_w, 24.0], egui::TextEdit::singleline(&mut modal.working_dir));
                        ui.end_row();
                        ui.label("Launch Args:");
                        ui.add_sized([input_w, 24.0], egui::TextEdit::singleline(&mut modal.args));
                        ui.end_row();
                        ui.label("Config / Log:");
                        ui.horizontal(|ui| {
                            ui.add_sized([(input_w - 38.0).max(100.0), 24.0], egui::TextEdit::singleline(&mut modal.config_path));
                            if ui.button("...").clicked() {
                                if let Some(f) = rfd::FileDialog::new().pick_file() {
                                    modal.config_path = f.to_string_lossy().to_string();
                                }
                            }
                        });
                        ui.end_row();
                        ui.label("Collections:");
                        ui.add_sized(
                            [input_w, 24.0],
                            egui::TextEdit::singleline(&mut modal.collections_text)
                                .hint_text("Comma-separated, e.g. Action, Favorites"),
                        );
                        ui.end_row();
                        ui.label("Category:");
                        ui.horizontal_wrapped(|ui| {
                            ui.selectable_value(&mut modal.category, GameCategory::PcGame, "PC Game");
                            ui.selectable_value(&mut modal.category, GameCategory::Emulator, "Port");
                            ui.selectable_value(&mut modal.category, GameCategory::Roblox, "Roblox");
                            ui.selectable_value(&mut modal.category, GameCategory::Other, "Other");
                        });
                        ui.end_row();
                        ui.label("Favorite:");
                        ui.checkbox(&mut modal.is_favorite, "Pin to Favorites");
                        ui.end_row();
                    });
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    if ui.add(styled_btn("Save", pal, 80.0, 28.0, true)).clicked() {
                        save_clicked = true;
                        keep_open = false;
                    }
                    if ui.add(styled_btn("Cancel", pal, 80.0, 28.0, false)).clicked() {
                        keep_open = false;
                    }
                });
            });

        if save_clicked && !modal.name.trim().is_empty() && !modal.exe_path.trim().is_empty() {
            let cfg = (!modal.config_path.trim().is_empty())
                .then(|| modal.config_path.trim().to_string());
            let collections: Vec<String> = modal
                .collections_text
                .split(',')
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect();

            if let Some(id) = &modal.editing_id {
                if let Some(g) = self.store.games.iter_mut().find(|x| &x.id == id) {
                    g.name = modal.name.trim().to_string();
                    g.exe_path = modal.exe_path.trim().to_string();
                    g.working_dir = modal.working_dir.trim().to_string();
                    g.args = modal.args.trim().to_string();
                    g.config_path = cfg;
                    g.collections = collections;
                    g.category = modal.category.clone();
                    g.is_favorite = modal.is_favorite;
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
                    is_favorite: modal.is_favorite,
                    collections,
                    source: GameSource::Manual,
                    install_dir: Some(modal.working_dir.trim().to_string()),
                    store_app_id: None,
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

fn apply_theme(ctx: &egui::Context, theme: AppTheme) {
    let pal = palette_for(theme);
    let mut visuals = match theme {
        AppTheme::Dark => egui::Visuals::dark(),
        AppTheme::Light => egui::Visuals::light(),
    };
    visuals.window_fill = pal.bg_card;
    visuals.window_rounding = Rounding::same(10.0);
    visuals.window_stroke = Stroke::new(1.0_f32, pal.border_card);
    visuals.panel_fill = pal.bg_app;
    visuals.widgets.noninteractive.bg_fill = pal.bg_card;
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, pal.text_secondary);
    visuals.widgets.inactive.bg_fill = pal.bg_surface;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, pal.border_subtle);
    visuals.widgets.inactive.rounding = Rounding::same(6.0);
    visuals.widgets.hovered.bg_fill = match theme {
        AppTheme::Dark => Color32::from_rgb(41, 52, 74),
        AppTheme::Light => Color32::from_rgb(203, 213, 225),
    };
    visuals.widgets.hovered.rounding = Rounding::same(6.0);
    visuals.widgets.active.bg_fill = pal.accent_blue;
    visuals.widgets.active.rounding = Rounding::same(6.0);
    visuals.selection.bg_fill = pal.accent_blue;
    ctx.set_visuals(visuals);

    let mut style = (*ctx.style()).clone();
    style.spacing.button_padding = Vec2::new(10.0, 5.0);
    style.spacing.interact_size.y = 24.0;
    ctx.set_style(style);
}

fn score_color(score: u8, pal: &Palette) -> Color32 {
    if score >= 85 {
        pal.accent_green
    } else if score >= 60 {
        pal.accent_amber
    } else {
        pal.accent_red
    }
}

fn severity_color(sev: Severity, pal: &Palette) -> Color32 {
    match sev {
        Severity::Ok => pal.accent_green,
        Severity::Recommendation => pal.accent_sky,
        Severity::Warn => pal.accent_amber,
        Severity::Critical => pal.accent_red,
    }
}

fn nav_chip_btn(label: &str, selected: bool, pal: &Palette, width: f32) -> egui::Button<'static> {
    egui::Button::new(
        RichText::new(label.to_string())
            .size(12.8)
            .strong()
            .color(if selected {
                Color32::WHITE
            } else {
                pal.text_secondary
            }),
    )
    .fill(if selected {
        pal.accent_blue
    } else {
        Color32::TRANSPARENT
    })
    .stroke(Stroke::new(
        1.0_f32,
        if selected {
            pal.accent_blue
        } else {
            Color32::TRANSPARENT
        },
    ))
    .rounding(Rounding::same(8.0))
    .min_size(Vec2::new(width, 30.0))
}

fn pill_tab_btn(label: &str, selected: bool, pal: &Palette) -> egui::Button<'static> {
    egui::Button::new(
        RichText::new(label.to_string()).size(12.0).color(if selected {
            Color32::WHITE
        } else {
            pal.text_secondary
        }),
    )
    .fill(if selected { pal.accent_blue } else { pal.bg_surface })
    .stroke(Stroke::new(
        1.0_f32,
        if selected {
            pal.accent_blue
        } else {
            pal.border_subtle
        },
    ))
    .rounding(Rounding::same(14.0))
    .min_size(Vec2::new(0.0, 25.0))
}

fn styled_btn(
    label: &str,
    pal: &Palette,
    width: f32,
    height: f32,
    primary: bool,
) -> egui::Button<'static> {
    egui::Button::new(
        RichText::new(label.to_string()).size(12.0).strong().color(if primary {
            Color32::WHITE
        } else {
            pal.text_primary
        }),
    )
    .fill(if primary { pal.accent_blue } else { pal.bg_surface })
    .stroke(Stroke::new(
        1.0_f32,
        if primary { pal.accent_blue } else { pal.border_subtle },
    ))
    .rounding(Rounding::same(6.0))
    .min_size(Vec2::new(width, height))
}

fn card_action_btn(
    label: &str,
    width: f32,
    height: f32,
    danger: bool,
    pal: &Palette,
) -> egui::Button<'static> {
    let fg = if danger { pal.accent_red } else { pal.text_primary };
    egui::Button::new(RichText::new(label.to_string()).size(11.2).color(fg))
        .fill(pal.bg_surface)
        .stroke(Stroke::new(1.0_f32, pal.border_subtle))
        .rounding(Rounding::same(6.0))
        .min_size(Vec2::new(width, height))
}

fn pill(ui: &mut egui::Ui, text: &str, dot_color: Color32, pal: &Palette) {
    egui::Frame::none()
        .fill(pal.bg_surface)
        .stroke(Stroke::new(1.0_f32, pal.border_subtle))
        .rounding(Rounding::same(16.0))
        .inner_margin(egui::Margin::symmetric(9.0, 4.0))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 5.0;
                let (rect, _) = ui.allocate_exact_size(Vec2::splat(8.0), egui::Sense::hover());
                ui.painter().circle_filled(rect.center(), 4.0, dot_color);
                ui.label(RichText::new(text).size(11.5).color(pal.text_primary));
            });
        });
}

fn small_badge(ui: &mut egui::Ui, text: &str, bg: Color32) {
    egui::Frame::none()
        .fill(bg)
        .rounding(Rounding::same(5.0))
        .inner_margin(egui::Margin::symmetric(6.0, 2.0))
        .show(ui, |ui| {
            ui.label(RichText::new(text).size(10.5).color(Color32::WHITE));
        });
}

fn alert_banner(ui: &mut egui::Ui, text: &str, bg: Color32, fg: Color32) {
    egui::Frame::none()
        .fill(bg)
        .rounding(Rounding::same(8.0))
        .inner_margin(egui::Margin::symmetric(12.0, 6.0))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new(text).size(11.8).strong().color(fg));
        });
}

fn kpi_card(
    ui: &mut egui::Ui,
    width: f32,
    label: &str,
    value: &str,
    sub: &str,
    accent: Color32,
    pal: &Palette,
) {
    ui.allocate_ui_with_layout(
        Vec2::new(width, 0.0),
        egui::Layout::top_down(egui::Align::Min),
        |ui| {
            ui.set_width(width);
            egui::Frame::none()
                .fill(pal.bg_card)
                .stroke(Stroke::new(1.0_f32, pal.border_card))
                .rounding(Rounding::same(10.0))
                .inner_margin(egui::Margin::symmetric(12.0, 10.0))
                .show(ui, |ui| {
                    let iw = (width - 26.0).max(110.0);
                    ui.set_width(iw);
                    ui.vertical(|ui| {
                        ui.label(RichText::new(label).size(10.2).strong().color(pal.text_muted));
                        ui.add_space(3.0);
                        ui.add(
                            egui::Label::new(
                                RichText::new(value).size(18.5).strong().color(accent),
                            )
                            .truncate(),
                        );
                        ui.add_space(2.0);
                        ui.add(
                            egui::Label::new(
                                RichText::new(sub).size(10.8).color(pal.text_secondary),
                            )
                            .truncate(),
                        );
                    });
                });
        },
    );
}

fn settings_section(
    ui: &mut egui::Ui,
    title: &str,
    pal: &Palette,
    body: impl FnOnce(&mut egui::Ui),
) {
    egui::Frame::none()
        .fill(pal.bg_card)
        .stroke(Stroke::new(1.0_f32, pal.border_card))
        .rounding(Rounding::same(10.0))
        .inner_margin(egui::Margin::same(12.0))
        .show(ui, |ui| {
            ui.set_width((ui.available_width() - 26.0).max(200.0));
            ui.label(RichText::new(title).size(10.8).strong().color(pal.text_muted));
            ui.add_space(6.0);
            body(ui);
        });
}

fn draw_progress_bar(
    ui: &mut egui::Ui,
    width: f32,
    height: f32,
    frac: f32,
    fill: Color32,
    bg: Color32,
) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, height), egui::Sense::hover());
    ui.painter().rect_filled(rect, Rounding::same(height * 0.5), bg);
    let fw = (rect.width() * frac.clamp(0.0, 1.0)).max(0.0);
    if fw > 0.5 {
        let fg = Rect::from_min_size(rect.min, Vec2::new(fw, height));
        ui.painter().rect_filled(fg, Rounding::same(height * 0.5), fill);
    }
}

fn draw_sparkline_card(
    ui: &mut egui::Ui,
    width: f32,
    height: f32,
    title: &str,
    series: &VecDeque<Option<f32>>,
    max_val: f32,
    color: Color32,
    latest: &str,
    pal: &Palette,
) {
    ui.allocate_ui_with_layout(
        Vec2::new(width, 0.0),
        egui::Layout::top_down(egui::Align::Min),
        |ui| {
            ui.set_width(width);
            egui::Frame::none()
                .fill(pal.bg_card)
                .stroke(Stroke::new(1.0_f32, pal.border_card))
                .rounding(Rounding::same(10.0))
                .inner_margin(egui::Margin::same(11.0))
                .show(ui, |ui| {
                    let iw = (width - 24.0).max(110.0);
                    ui.set_width(iw);
                    ui.vertical(|ui| {
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(title)
                                    .size(11.8)
                                    .strong()
                                    .color(pal.text_secondary),
                            );
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    ui.label(
                                        RichText::new(latest).size(14.0).strong().color(color),
                                    );
                                },
                            );
                        });
                        ui.add_space(6.0);
                        let gh = (height - 46.0).max(46.0);
                        let (rect, _) =
                            ui.allocate_exact_size(Vec2::new(iw, gh), egui::Sense::hover());
                        ui.painter()
                            .rect_filled(rect, Rounding::same(6.0), pal.bg_surface);

                        let valid_pts: Vec<(usize, f32)> = series
                            .iter()
                            .enumerate()
                            .filter_map(|(i, v)| v.map(|n| (i, n)))
                            .collect();

                        if valid_pts.len() >= 2 {
                            let n = (series.len().max(2) - 1) as f32;
                            let pts: Vec<egui::Pos2> = valid_pts
                                .iter()
                                .map(|(idx, v)| {
                                    let x = rect.left() + (*idx as f32 / n) * rect.width();
                                    let y = rect.bottom()
                                        - ((*v / max_val).clamp(0.0, 1.0)) * rect.height();
                                    egui::pos2(x, y)
                                })
                                .collect();
                            ui.painter()
                                .add(egui::Shape::line(pts, Stroke::new(2.0_f32, color)));
                        } else {
                            ui.painter().text(
                                rect.center(),
                                egui::Align2::CENTER_CENTER,
                                if latest == "N/A" {
                                    "Sensor N/A"
                                } else {
                                    "Collecting..."
                                },
                                FontId::proportional(11.0),
                                pal.text_muted,
                            );
                        }
                    });
                });
        },
    );
}

fn render_finding_row(
    ui: &mut egui::Ui,
    f: &Finding,
    row_w: f32,
    pal: &Palette,
) -> Option<FixAction> {
    let mut clicked = None;
    let dot_color = severity_color(f.severity, pal);
    let inner_w = (row_w - 22.0).max(180.0);
    let border_col = match f.severity {
        Severity::Critical => Color32::from_rgb(127, 29, 29),
        Severity::Warn => Color32::from_rgb(113, 63, 18),
        Severity::Recommendation => Color32::from_rgb(30, 64, 110),
        Severity::Ok => pal.border_subtle,
    };

    egui::Frame::none()
        .fill(pal.bg_card)
        .stroke(Stroke::new(1.0_f32, border_col))
        .rounding(Rounding::same(8.0))
        .inner_margin(egui::Margin::symmetric(10.0, 7.0))
        .show(ui, |ui| {
            ui.set_width(inner_w);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                let (dot_rect, _) =
                    ui.allocate_exact_size(Vec2::new(8.0, 20.0), egui::Sense::hover());
                ui.painter().circle_filled(dot_rect.center(), 4.0, dot_color);

                let text_w = if f.fix.is_some() {
                    (inner_w - 134.0).max(120.0)
                } else {
                    (inner_w - 20.0).max(140.0)
                };
                ui.allocate_ui_with_layout(
                    Vec2::new(text_w, 0.0),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        ui.label(RichText::new(&f.title).size(12.2).strong().color(pal.text_primary));
                        ui.label(RichText::new(&f.detail).size(11.0).color(pal.text_secondary));
                    },
                );

                if let (Some(action), Some(label)) = (&f.fix, &f.fix_label) {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let b = styled_btn(
                            label,
                            pal,
                            92.0,
                            24.0,
                            f.severity != Severity::Ok,
                        );
                        if ui.add(b).clicked() {
                            clicked = Some(action.clone());
                        }
                    });
                }
            });
        });
    clicked
}

fn paint_bottom_scrim(ui: &egui::Ui, rect: Rect, light: bool) {
    let scrim = Rect::from_min_max(egui::pos2(rect.left(), rect.bottom() - 26.0), rect.max);
    ui.painter().rect_filled(
        scrim,
        Rounding {
            nw: 0.0,
            ne: 0.0,
            sw: 8.0,
            se: 8.0,
        },
        if light {
            Color32::from_rgba_unmultiplied(15, 23, 42, 34)
        } else {
            Color32::from_rgba_unmultiplied(0, 0, 0, 88)
        },
    );
}

fn center_crop_uv(img_size: Vec2, target_size: Vec2) -> Rect {
    if img_size.x <= 0.0 || img_size.y <= 0.0 || target_size.x <= 0.0 || target_size.y <= 0.0 {
        return Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
    }
    let img_a = img_size.x / img_size.y;
    let tgt_a = target_size.x / target_size.y;
    if img_a > tgt_a {
        let pad = (1.0 - tgt_a / img_a) * 0.5;
        Rect::from_min_max(egui::pos2(pad, 0.0), egui::pos2(1.0 - pad, 1.0))
    } else {
        let pad = (1.0 - img_a / tgt_a) * 0.5;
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
