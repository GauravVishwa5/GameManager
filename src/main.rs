#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod icon_extract;
mod models;
mod optimizer;
mod system_ops;
mod ui;

use eframe::egui;
use ui::GameManagerApp;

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
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("Game Hub — GTX 1650 Launcher")
        .with_inner_size([1120.0, 740.0])
        .with_min_inner_size([640.0, 480.0]);
    if let Some(icon) = load_app_icon() {
        viewport = viewport.with_icon(icon);
    }

    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };

    let open_optimizer_on_start = std::env::args().any(|a| a == "--optimizer");
    eframe::run_native(
        "Game Hub",
        options,
        Box::new(move |cc| {
            let mut app = GameManagerApp::new(cc);
            if open_optimizer_on_start {
                app.open_optimizer(None);
            }
            Ok(Box::new(app))
        }),
    )
}
