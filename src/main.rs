#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod config_manager;
mod crash_monitor;
mod firewall;
mod hardware;
mod icon_extract;
mod library;
mod models;
mod optimizer;
mod performance;
mod statistics;
mod storage;
mod system_ops;
mod ui;
#[cfg(test)]
mod tests;

use eframe::egui;
use ui::{GameManagerApp, NavPage};

fn load_app_icon() -> Option<egui::IconData> {
    let bytes = include_bytes!("../assets/game_hub.png");
    let img = image::load_from_memory(bytes).ok()?.to_rgba8();
    let (width, height) = img.dimensions();
    Some(egui::IconData {
        rgba: img.into_raw(),
        width,
        height,
    })
}

fn main() -> eframe::Result<()> {
    let initial_settings = system_ops::load_store().settings;
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("Game Hub v0.2.0 — Windows Gaming Companion")
        .with_inner_size([1200.0, 760.0])
        .with_min_inner_size([720.0, 500.0])
        .with_maximized(initial_settings.open_maximized && !initial_settings.launch_minimized);
    if let Some(icon) = load_app_icon() {
        viewport = viewport.with_icon(icon);
    }

    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };

    let args: Vec<String> = std::env::args().collect();
    let open_optimizer_on_start = args.iter().any(|a| a == "--optimizer");
    let start_tab = args.iter().find_map(|a| a.strip_prefix("--tab=")).map(|t| match t {
        "library" => NavPage::Library,
        "performance" => NavPage::Performance,
        "statistics" => NavPage::Statistics,
        "tools" => NavPage::Tools,
        "settings" => NavPage::Settings,
        _ => NavPage::Dashboard,
    });

    eframe::run_native(
        "Game Hub",
        options,
        Box::new(move |cc| {
            let mut app = GameManagerApp::new(cc);
            if open_optimizer_on_start {
                app.set_page(NavPage::Performance);
            } else if let Some(page) = start_tab {
                app.set_page(page);
            }
            Ok(Box::new(app))
        }),
    )
}
